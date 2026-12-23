// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Commodore 64 tunes: a 6502 and one to three SID chips.

mod cia;
mod memory;
mod sid_file;

use super::{Engine, EngineError, Frame, Module, Progress, Trace, TuneInfo, Voice, Voices};
use memory::C64Memory;
use mos6502::cpu::CPU;
use mos6502::instruction::Nmos6502;
use mos6502::memory::{Bus, IRQ_INTERRUPT_VECTOR_HI, IRQ_INTERRUPT_VECTOR_LO};
use mos6502::registers::{StackPointer, Status};
use residfp::clock;
pub use residfp::{ChipModel, SamplingMethod};
use sid_file::SidFile;
use std::{error, fmt};
const PAL_FRAME_CYCLES: u32 = 19_656;
const NTSC_FRAME_CYCLES: u32 = 17_045;

/// Ring buffer size for oscilloscope display (~23ms at 44.1kHz)
const SCOPE_BUFFER_SIZE: usize = 1024;
/// Envelope sampling divisor (sample envelope every N audio samples)
const ENVELOPE_SAMPLE_DIVISOR: usize = 4;

/// Sentinel return address pushed onto the stack so JSR'd routines RTS to $0000,
/// where we plant an RTS opcode to halt single-stepping cleanly.
const STACK_HIGH: u16 = 0x01FF;
const STACK_LOW: u16 = 0x01FE;
const STACK_BASE: u16 = 0x0100;
const STACK_SENTINEL: u8 = 0xFF;
const STACK_POINTER_INIT: u8 = 0xFD;
const RTS_OPCODE: u8 = 0x60;
/// Where the CPU's PC parks when no init/play routine is running.
/// Init returns here (we exit `run_init`); PSID play routines RTS here too.
const SENTINEL_PC: u16 = 0x0000;
/// Cycle limit for a single play-routine call. Replaces the prior 100k step limit
/// (~3 cycles per instruction average → 300k cycles is the cycle equivalent).
const MAX_PLAY_CYCLES: u64 = 300_000;
/// Nominal 6502 IRQ entry cost (3 stack pushes + 2 vector reads).
const IRQ_ENTRY_CYCLES: u64 = 7;

/// Voices on one SID chip.
const VOICES_PER_CHIP: usize = 3;
/// Envelope counters are 8 bits wide.
const ENVELOPE_MAX: f32 = 255.0;

/// The user's preferences for SID tunes; they apply to every tune played.
#[derive(Debug, Clone, Copy)]
pub struct SidSettings {
    /// Chip to use instead of the one the file asks for.
    pub chip: Option<ChipModel>,
    /// Sound quality against CPU use.
    pub sampling: SamplingMethod,
    /// Use the EKV transistor-model filter. Only affects the 6581.
    pub ekv_filter: bool,
}

/// How the play routine gets driven for the current tune.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DriveMode {
    /// PSID with `speed` bit clear: kick `play()` every PAL/NTSC frame.
    Frame,
    /// PSID with `speed` bit set: poll CIA1 Timer A; tune sets the latch.
    /// The "2x speed" tunes in HVSC pick this path.
    PsidCia,
    /// RSID (or PSID with `play_address == 0`): tune installs its own IRQ vector;
    /// mos6502 services CIA IRQ via the KERNAL stub.
    Interrupt,
}

/// SID engine combining 6502 CPU and SID chip emulation.
///
/// Executes the SID tune's play routine at the correct frame rate while
/// generating audio samples. Supports PAL/NTSC timing, both SID chip models,
/// and multi-SID tunes (2-3 SIDs for 6-9 voices).
pub struct SidEngine {
    /// 6502 CPU with C64 memory map
    cpu: CPU<C64Memory, Nmos6502>,
    /// The tune; each subsong starts again from it
    file: SidFile,
    /// CPU cycles per video frame (PAL: 19656, NTSC: 17045)
    cycles_per_frame: u32,
    /// Fractional cycles to run per audio sample
    cycles_per_sample: f64,
    /// Accumulated fractional cycles between samples
    cycle_accumulator: f64,
    /// Cycles elapsed in current frame
    frame_cycle_count: u32,
    /// Per-voice envelope history for oscilloscope display (3 per SID)
    envelope_history: Vec<Box<[f32; SCOPE_BUFFER_SIZE]>>,
    /// Write position in envelope ring buffers
    envelope_write_pos: usize,
    /// Counter for downsampling envelope captures
    envelope_sample_counter: usize,
    /// Chip models for each SID (1-3 entries)
    chip_models: Vec<ChipModel>,
    /// System clock frequency (PAL or NTSC)
    clock_hz: u32,
    /// Audio output sample rate
    sample_rate: u32,
    /// What the file says, kept in step with the subsong and chips in use
    info: TuneInfo,
    /// The chip that `cycle_hardware` switches next
    next_chip: usize,
    /// Resampling method for SID audio output
    sampling_method: SamplingMethod,
    /// Kept because every new chip starts with the standard filter
    ekv_filter: bool,
    /// Cycles since the CPU last left `SENTINEL_PC`; reset when it returns. Catches
    /// runaway play routines and IRQ handlers stuck in a tight loop.
    cpu_busy_cycles: u64,
    /// Speed bits are per song, so a "1x" track followed by a "2x" track in the
    /// same file must re-derive this.
    drive_mode: DriveMode,
}

/// Errors that can occur while initializing or running SID routines.
#[derive(Debug, PartialEq, Eq)]
pub enum SidError {
    /// The init routine never returned before the step limit.
    InitTimeout { steps: u32, address: u16 },
    /// Init wrote to hardware we don't emulate (VIC raster IRQ, CIA2 NMI).
    /// The tune may technically be playable but our minimal emulator can't drive it.
    UnsupportedHardware { addresses: Vec<u16> },
    /// A play routine or interrupt handler never returned.
    Stuck { address: u16 },
}

impl fmt::Display for SidError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InitTimeout { steps, address } => {
                write!(
                    f,
                    "SID init routine at ${address:04X} exceeded {steps} steps"
                )
            }
            Self::UnsupportedHardware { addresses } => {
                let list = addresses
                    .iter()
                    .map(|a| format!("${a:04X}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                write!(
                    f,
                    "Tune writes to unsupported hardware ({list}) — likely needs \
                    VIC raster IRQ or CIA2 NMI emulation"
                )
            }
            Self::Stuck { address } => write!(
                f,
                "CPU stuck for {MAX_PLAY_CYCLES} cycles at PC=${address:04X}"
            ),
        }
    }
}

impl error::Error for SidError {}

impl From<SidError> for EngineError {
    fn from(why: SidError) -> Self {
        Self::Failed(Box::new(why))
    }
}

type SidResult<T> = Result<T, SidError>;

impl SidEngine {
    /// Builds a machine for the tune, with timing from the PAL/NTSC flag in the
    /// header, and starts `song` (1-indexed) on it.
    fn new(file: SidFile, song: u16, sample_rate: u32, settings: SidSettings) -> SidResult<Self> {
        let (clock_hz, cycles_per_frame) = timing_from_file(&file);
        let chip_models = file.preferred_chip_models(settings.chip);
        let memory = build_memory(
            &file,
            &chip_models,
            sample_rate,
            clock_hz,
            settings.sampling,
        );
        let voice_count = chip_models.len() * VOICES_PER_CHIP;

        let mut engine = Self {
            cpu: CPU::new(memory, Nmos6502),
            cycles_per_frame,
            cycles_per_sample: f64::from(clock_hz) / f64::from(sample_rate),
            cycle_accumulator: 0.0,
            frame_cycle_count: 0,
            envelope_history: vec![Box::new([0.0; SCOPE_BUFFER_SIZE]); voice_count],
            envelope_write_pos: 0,
            envelope_sample_counter: 0,
            info: tune_info(&file, song, &chip_models),
            file,
            chip_models,
            clock_hz,
            sample_rate,
            next_chip: 0,
            sampling_method: settings.sampling,
            ekv_filter: settings.ekv_filter,
            cpu_busy_cycles: 0,
            drive_mode: DriveMode::Frame,
        };
        engine.load_song(song)?;
        engine.apply_ekv_filter();
        Ok(engine)
    }

    /// Runs the emulation up to the next audio sample and returns it.
    ///
    /// Cycle-accurate: every CPU instruction is single-stepped, and CIA/SID/audio
    /// timers all advance by the same `elapsed` cycle delta from `cpu.cycles`.
    fn next_sample(&mut self) -> SidResult<f32> {
        self.cycle_accumulator += self.cycles_per_sample;
        while self.cycle_accumulator >= 1.0 {
            self.advance_one_step()?;
        }
        let sids = &self.cpu.memory.sids;
        let sum = sids.iter().map(|s| i32::from(s.sid.output())).sum();
        Ok(mix_sample(sum, sids.len()))
    }

    /// Drives the emulator forward by one CPU instruction (or one idle cycle when no
    /// routine is running) and ticks all per-cycle peripherals by the same delta.
    fn advance_one_step(&mut self) -> SidResult<()> {
        let at_sentinel = self.cpu.registers.program_counter == SENTINEL_PC;

        // Only RSID-style tunes route CIA IRQs through mos6502's vector. PSID
        // (frame or CIA-poll) keeps the CPU at the sentinel and the player
        // dispatches play() directly.
        let irq_at_sentinel = at_sentinel
            && self.drive_mode == DriveMode::Interrupt
            && self.cpu.memory.irq_pending()
            && !self
                .cpu
                .registers
                .status
                .contains(Status::PS_DISABLE_INTERRUPTS);

        let elapsed = if irq_at_sentinel {
            // Manually vector — single-stepping the RTS at $0000 would pop garbage.
            self.force_irq_service();
            IRQ_ENTRY_CYCLES
        } else if at_sentinel {
            1
        } else {
            let prev = self.cpu.cycles;
            self.cpu.single_step();
            self.cpu.cycles - prev
        };

        // Frame-mode tunes never observe CIA1, so skip the timer arithmetic entirely.
        if self.drive_mode != DriveMode::Frame {
            self.cpu.memory.tick(elapsed);
        }
        #[allow(clippy::cast_possible_truncation)]
        let elapsed_u32 = elapsed as u32;
        for sid_chip in &mut self.cpu.memory.sids {
            sid_chip.sid.clock_delta(elapsed_u32);
        }

        self.cycle_accumulator -= elapsed as f64;
        self.frame_cycle_count = self.frame_cycle_count.saturating_add(elapsed_u32);

        // PC away from the sentinel = a play routine or IRQ handler is running;
        // a too-long stretch trips the runaway-routine timeout.
        if self.cpu.registers.program_counter != SENTINEL_PC {
            self.cpu_busy_cycles = self.cpu_busy_cycles.saturating_add(elapsed);
            if self.cpu_busy_cycles > MAX_PLAY_CYCLES {
                return Err(SidError::Stuck {
                    address: self.cpu.registers.program_counter,
                });
            }
            return Ok(());
        }
        self.cpu_busy_cycles = 0;

        if self.should_kick_play() {
            reset_stack_pointer(&mut self.cpu);
            // Re-apply banking on every kick: init may have left $01 elsewhere,
            // and libsidplayfp's psiddrv refreshes it before each play call.
            self.cpu
                .memory
                .set_bank_config(psid_iomap(self.file.play_address));
            self.cpu.registers.program_counter = self.file.play_address;
        }

        Ok(())
    }

    /// True when the CPU is idle at the sentinel and the active drive-mode says
    /// it's time to invoke `play()`. RSID/Interrupt mode never kicks here — it
    /// services the IRQ via the CPU vector path instead.
    fn should_kick_play(&mut self) -> bool {
        if self.file.play_address == 0 {
            return false;
        }
        match self.drive_mode {
            DriveMode::Frame => {
                if self.frame_cycle_count >= self.cycles_per_frame {
                    self.frame_cycle_count -= self.cycles_per_frame;
                    true
                } else {
                    false
                }
            }
            DriveMode::PsidCia => self.cpu.memory.cia1_take_timer_a_underflow(),
            DriveMode::Interrupt => false,
        }
    }

    /// Mimics mos6502's `service_interrupt` without executing whatever opcode lives
    /// at the current PC. Used to wake the CPU from the sentinel when CIA1 fires.
    fn force_irq_service(&mut self) {
        let [pc_lo, pc_hi] = self.cpu.registers.program_counter.to_le_bytes();
        self.push_byte(pc_hi);
        self.push_byte(pc_lo);
        let status = self.cpu.registers.status & !Status::PS_BRK;
        self.push_byte(status.bits());
        self.cpu
            .registers
            .status
            .insert(Status::PS_DISABLE_INTERRUPTS);
        let lo = self.cpu.memory.get_byte(IRQ_INTERRUPT_VECTOR_LO);
        let hi = self.cpu.memory.get_byte(IRQ_INTERRUPT_VECTOR_HI);
        self.cpu.registers.program_counter = u16::from_le_bytes([lo, hi]);
    }

    fn push_byte(&mut self, val: u8) {
        let sp = self.cpu.registers.stack_pointer.0;
        self.cpu.memory.set_byte(STACK_BASE | u16::from(sp), val);
        self.cpu.registers.stack_pointer = StackPointer(sp.wrapping_sub(1));
    }

    /// Captures envelope history at reduced rate for oscilloscope display.
    fn capture_envelope_history(&mut self) {
        self.envelope_sample_counter += 1;
        if self.envelope_sample_counter < ENVELOPE_SAMPLE_DIVISOR {
            return;
        }
        self.envelope_sample_counter = 0;

        let mut voice_idx = 0;
        for sid_chip in &self.cpu.memory.sids {
            let state = sid_chip.sid.read_state();
            for &env in &state.envelope_counter {
                if voice_idx < self.envelope_history.len() {
                    self.envelope_history[voice_idx][self.envelope_write_pos] =
                        f32::from(env) / ENVELOPE_MAX;
                }
                voice_idx += 1;
            }
        }
        self.envelope_write_pos = (self.envelope_write_pos + 1) % SCOPE_BUFFER_SIZE;
    }

    /// Returns envelope history for each voice, ordered oldest to newest.
    fn envelope_samples(&self) -> impl Iterator<Item = Vec<f32>> + '_ {
        self.envelope_history.iter().map(|history| {
            // Older samples sit after the write head; chain them in front of the newer prefix.
            let (head, tail) = history.split_at(self.envelope_write_pos);
            tail.iter().chain(head).copied().collect()
        })
    }

    /// Hardware only lets ENV3 ($D41C) be read; emulation shows every voice.
    fn envelope_levels(&self) -> impl Iterator<Item = f32> + '_ {
        let chips = self.cpu.memory.sids.iter();
        chips
            .flat_map(|chip| chip.sid.read_state().envelope_counter)
            .map(|envelope| f32::from(envelope) / ENVELOPE_MAX)
    }

    /// Starts `song` (1-indexed) from a clean slate, whether it is the first or a
    /// later one, so that a song always begins the same way.
    fn load_song(&mut self, song: u16) -> SidResult<()> {
        self.cpu.memory.clear_zeropage_and_stack();
        self.cpu
            .memory
            .load(self.file.load_address, &self.file.data);

        for sid_chip in &mut self.cpu.memory.sids {
            sid_chip.sid.reset();
        }

        self.cpu.registers.index_x = 0;
        self.cpu.registers.index_y = 0;
        // The CPU resets with interrupts masked, which would mute RSID tunes that
        // leave enabling them to the player.
        self.cpu.registers.status = Status::empty();

        setup_stack_for_rts(&mut self.cpu);
        #[allow(clippy::cast_possible_truncation)]
        let song_index = song.saturating_sub(1) as u8;
        self.cpu.registers.accumulator = song_index;
        self.cpu.registers.program_counter = self.file.init_address;

        // Apply PSID-driver banking before init so tunes loaded into KERNAL or
        // BASIC ROM space (e.g. Cobra at $F100) execute from RAM, not the stub.
        self.cpu
            .memory
            .set_bank_config(psid_iomap(self.file.init_address));
        run_init(&mut self.cpu, self.file.init_address)?;
        check_supported_hardware(&self.cpu)?;

        // Drive mode is per-song (PSID `speed` is a 32-bit-per-song bitmap), so
        // re-derive even for an in-file song change.
        self.apply_drive_mode(song);

        self.cycle_accumulator = 0.0;
        self.frame_cycle_count = 0;
        self.cpu_busy_cycles = 0;
        Ok(())
    }

    /// Picks the play-dispatch mode for `song` and pushes the bus IRQ-routing flag
    /// in lockstep so PSID modes never see mos6502 service a CIA IRQ.
    fn apply_drive_mode(&mut self, song: u16) {
        self.drive_mode = if self.file.is_interrupt_driven() {
            DriveMode::Interrupt
        } else if self.file.uses_cia_timing(song) {
            DriveMode::PsidCia
        } else {
            DriveMode::Frame
        };
        self.cpu
            .memory
            .set_cia_irq_routed(self.drive_mode == DriveMode::Interrupt);
    }

    /// Swaps one chip (0-indexed) for the other model without a break in the sound.
    fn switch_chip_model(&mut self, sid_index: usize) {
        // Save current register state before replacing the chip.
        let state = self.cpu.memory.sids[sid_index].sid.read_state();

        let new_model = match self.chip_models[sid_index] {
            ChipModel::Mos6581 => ChipModel::Mos8580,
            ChipModel::Mos8580 => ChipModel::Mos6581,
        };
        self.chip_models[sid_index] = new_model;

        self.cpu.memory.set_chip_model(sid_index, new_model);
        self.cpu.memory.sids[sid_index]
            .sid
            .set_sampling_parameters(self.sampling_method, self.clock_hz, self.sample_rate)
            .unwrap();

        self.apply_ekv_filter();

        // Restore writable registers (0x00-0x18) to maintain playback.
        for (reg, &val) in state.sid_register[..0x19].iter().enumerate() {
            #[allow(clippy::cast_possible_truncation)]
            self.cpu.memory.sids[sid_index].sid.write(reg as u8, val);
        }
    }

    /// The underlying library only offers a toggle, so ask each chip first.
    fn apply_ekv_filter(&mut self) {
        for chip in &mut self.cpu.memory.sids {
            if chip.sid.is_ekv_filter_enabled() != self.ekv_filter {
                chip.sid.toggle_ekv_filter();
            }
        }
    }
}

impl Engine for SidEngine {
    fn render(&mut self, out: &mut [Frame]) -> Result<Progress, EngineError> {
        for frame in out {
            *frame = [self.next_sample()?; 2];
            self.capture_envelope_history();
        }
        Ok(Progress::Playing)
    }

    fn select_subsong(&mut self, subsong: u16) -> Result<(), EngineError> {
        self.info.subsong = subsong;
        Ok(self.load_song(subsong)?)
    }

    /// Switches one chip between 6581 and 8580, taking the chips in turn.
    fn cycle_hardware(&mut self) {
        self.switch_chip_model(self.next_chip);
        self.next_chip = (self.next_chip + 1) % self.chip_models.len();
        self.info.hardware = hardware_label(&self.chip_models);
    }

    fn info(&self) -> TuneInfo {
        self.info.clone()
    }

    fn voices(&self) -> Voices {
        let voices = self.envelope_levels().zip(self.envelope_samples());
        Voices {
            voices: voices
                .map(|(level, scope)| Voice { level, scope })
                .collect(),
            trace: Trace::Envelope,
        }
    }
}

/// Whether `bytes` are a PSID or RSID file.
pub fn recognises(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PSID") || bytes.starts_with(b"RSID")
}

/// Whether `bytes` parse, with something after the header.
pub fn is_sound(bytes: &[u8]) -> bool {
    SidFile::parse(bytes).is_ok_and(|file| !file.data.is_empty())
}

/// Starts a SID file at `subsong`, or at the one its header suggests.
pub fn open(
    module: &Module,
    subsong: Option<u16>,
    sample_rate: u32,
    settings: SidSettings,
) -> Result<Box<dyn Engine>, EngineError> {
    let sid_file =
        SidFile::parse(&module.bytes).map_err(|why| EngineError::Failed(Box::new(why)))?;
    let subsongs = subsong_count(&sid_file);
    // Headers can be wrong, so only a subsong the user chose is an error.
    let subsong = subsong.unwrap_or_else(|| sid_file.start_song.clamp(1, subsongs));
    if !(1..=subsongs).contains(&subsong) {
        return Err(EngineError::NoSuchSubsong { subsong, subsongs });
    }
    let engine = SidEngine::new(sid_file, subsong, sample_rate, settings)?;
    Ok(Box::new(engine))
}

/// Some headers claim to have no songs.
fn subsong_count(sid_file: &SidFile) -> u16 {
    sid_file.songs.max(1)
}

fn tune_info(sid_file: &SidFile, subsong: u16, chip_models: &[ChipModel]) -> TuneInfo {
    TuneInfo {
        title: sid_file.name.clone(),
        author: sid_file.author.clone(),
        released: sid_file.released.clone(),
        subsong,
        subsongs: subsong_count(sid_file),
        hardware: hardware_label(chip_models),
        md5: Some(sid_file.md5.clone()),
    }
}

/// "6581", or "2x SID: 6581+8580" for several chips.
fn hardware_label(models: &[ChipModel]) -> String {
    let names: Vec<_> = models.iter().copied().map(chip_model_name).collect();
    match names.as_slice() {
        [single] => (*single).to_string(),
        _ => format!("{}x SID: {}", names.len(), names.join("+")),
    }
}

const fn chip_model_name(model: ChipModel) -> &'static str {
    match model {
        ChipModel::Mos6581 => "6581",
        ChipModel::Mos8580 => "8580",
    }
}

/// PSID-driver `$01` value to apply for an entry-point address. Mirrors
/// libsidplayfp's `iomap`: tunes whose code lives in BASIC or KERNAL ROM space
/// need those ROMs banked out so the CPU executes the loaded RAM instead.
/// I/O at `$D000-$DFFF` stays mapped except when the tune itself sits there.
const fn psid_iomap(addr: u16) -> u8 {
    match addr {
        0x0000..=0x9FFF => 0x37, // C64 default: BASIC + KERNAL + I/O all in
        0xA000..=0xBFFF => 0x36, // BASIC out (tune lives in BASIC ROM space)
        0xC000..=0xCFFF => 0x35, // BASIC + KERNAL out
        0xD000..=0xDFFF => 0x34, // BASIC + KERNAL + I/O out (tune in I/O area)
        0xE000..=0xFFFF => 0x35, // BASIC + KERNAL out, I/O in
    }
}

fn timing_from_file(sid_file: &SidFile) -> (u32, u32) {
    if sid_file.is_pal() {
        (clock::PAL, PAL_FRAME_CYCLES)
    } else {
        (clock::NTSC, NTSC_FRAME_CYCLES)
    }
}

fn build_sid_configs(sid_file: &SidFile, chip_models: &[ChipModel]) -> Vec<(u16, ChipModel)> {
    sid_file
        .sid_addresses()
        .into_iter()
        .zip(chip_models.iter().copied())
        .collect()
}

fn build_memory(
    sid_file: &SidFile,
    chip_models: &[ChipModel],
    sample_rate: u32,
    clock_hz: u32,
    sampling_method: SamplingMethod,
) -> C64Memory {
    let mut memory = C64Memory::new(chip_models[0]);
    memory.configure_sids(&build_sid_configs(sid_file, chip_models));
    for sid_chip in &mut memory.sids {
        sid_chip
            .sid
            .set_sampling_parameters(sampling_method, clock_hz, sample_rate)
            .unwrap();
    }
    memory
}

fn setup_stack_for_rts(cpu: &mut CPU<C64Memory, Nmos6502>) {
    // Tunes expect JSR/RTS pairing; plant an RTS at $0000 and a $FFFF return on the stack.
    cpu.memory.set_byte(SENTINEL_PC, RTS_OPCODE);
    reset_stack_pointer(cpu);
}

fn reset_stack_pointer(cpu: &mut CPU<C64Memory, Nmos6502>) {
    cpu.memory.set_byte(STACK_HIGH, STACK_SENTINEL);
    cpu.memory.set_byte(STACK_LOW, STACK_SENTINEL);
    cpu.registers.stack_pointer = StackPointer(STACK_POINTER_INIT);
}

fn mix_sample(sum: i32, sid_count: usize) -> f32 {
    #[allow(clippy::cast_precision_loss)]
    let mixed = (sum as f32) / (sid_count as f32) / 32768.0;
    // Keep a small headroom: backends running at i16/u16 will wrap if a sample
    // converts to exactly i16::MAX, and downstream limiters dislike a hot 1.0.
    mixed.clamp(-0.999_5, 0.999_5)
}

fn run_init(cpu: &mut CPU<C64Memory, Nmos6502>, init_address: u16) -> SidResult<()> {
    run_routine(
        cpu,
        1_000_000,
        SidError::InitTimeout {
            steps: 1_000_000,
            address: init_address,
        },
    )
}

/// Runs the CPU synchronously until PC reaches `SENTINEL_PC` or the step limit is hit.
/// Used only for the init routine; `render` uses cycle-accurate stepping.
fn run_routine(
    cpu: &mut CPU<C64Memory, Nmos6502>,
    max_steps: u32,
    timeout_err: SidError,
) -> SidResult<()> {
    let mut steps = 0;
    while steps < max_steps {
        if cpu.registers.program_counter == SENTINEL_PC {
            return Ok(());
        }
        cpu.single_step();
        steps += 1;
    }
    Err(timeout_err)
}

/// Refuses tunes whose init touched VIC raster IRQ or CIA2 NMI registers.
fn check_supported_hardware(cpu: &CPU<C64Memory, Nmos6502>) -> SidResult<()> {
    let traps = cpu.memory.unsupported_hardware();
    if traps.is_empty() {
        Ok(())
    } else {
        Err(SidError::UnsupportedHardware {
            addresses: traps.to_vec(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAST: SidSettings = SidSettings {
        chip: None,
        sampling: SamplingMethod::Fast,
        ekv_filter: false,
    };

    macro_rules! fill_history {
        ($player:expr, $voice:expr, $offset:expr) => {
            for i in 0..SCOPE_BUFFER_SIZE {
                $player.envelope_history[$voice][i] = i as f32 + $offset;
            }
        };
    }

    macro_rules! assert_sid_registers_eq {
        ($a:expr, $b:expr, $range:expr) => {
            for reg in $range {
                assert_eq!(
                    $a.sid_register[reg], $b.sid_register[reg],
                    "register {reg:02X} mismatch"
                );
            }
        };
    }

    macro_rules! first_sid {
        ($player:expr) => {
            &$player.cpu.memory.sids[0].sid
        };
    }

    macro_rules! first_sid_mut {
        ($player:expr) => {
            &mut $player.cpu.memory.sids[0].sid
        };
    }

    macro_rules! test_sid {
        () => {
            SidFile {
                magic: "PSID".to_string(),
                version: 2,
                data_offset: 0x7c,
                load_address: 0x1000,
                init_address: 0x1000,
                play_address: 0x1003,
                songs: 1,
                start_song: 1,
                speed: 0,
                name: String::new(),
                author: String::new(),
                released: String::new(),
                flags: 0,
                data: vec![0x60, 0x60, 0x60],
                md5: String::new(),
                second_sid_address: None,
                third_sid_address: None,
            }
        };
    }

    fn load_fixture(name: &str) -> SidFile {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(name);
        SidFile::load(path).expect("load fixture sid")
    }

    #[test]
    fn envelope_samples_rotate_oldest_first() {
        let sid = test_sid!();
        let mut player = SidEngine::new(sid, 1, 44_100, FAST).expect("player init");

        fill_history!(player, 0, 0.0);
        fill_history!(player, 1, 1000.0);
        fill_history!(player, 2, 2000.0);
        player.envelope_write_pos = 3;

        let samples: Vec<_> = player.envelope_samples().collect();
        assert_eq!(samples[0][0], 3.0);
        assert_eq!(samples[0][1], 4.0);
        assert_eq!(samples[0].last().copied().unwrap(), 2.0);
        assert_eq!(samples[1][0], 1003.0);
        assert_eq!(samples[2][0], 2003.0);
    }

    #[test]
    fn switch_chip_preserves_sid_registers() {
        let sid = test_sid!();
        let mut player = SidEngine::new(sid, 1, 44_100, FAST).expect("player init");

        for reg in 0..=0x18 {
            first_sid_mut!(player).write(reg, reg);
        }
        let before = first_sid!(player).read_state();

        player.switch_chip_model(0);
        let after = first_sid!(player).read_state();

        assert_sid_registers_eq!(before, after, 0..=0x18);
    }

    #[test]
    fn mix_sample_limits_output() {
        assert_eq!(mix_sample(0, 1), 0.0);
        assert!(mix_sample(i32::MAX, 1) <= 1.0);
        assert!(mix_sample(i32::MIN, 1) >= -1.0);
        let clipped = mix_sample(40_000, 1);
        assert!(clipped < 0.999_6);
    }

    #[test]
    fn glitch_fixture_stays_within_i16_range() {
        const START_SONG: u16 = 1;
        let sid = load_fixture("Glitch.sid");
        let mut player = SidEngine::new(sid, START_SONG, 44_100, FAST).expect("player init");

        let mut buffer = vec![[0.0; 2]; 1024];
        let mut max_abs = 0.0f32;
        let mut max_i16 = i16::MIN;
        let mut min_i16 = i16::MAX;

        for _ in 0..64 {
            player.render(&mut buffer).expect("render");
            for &[s, _] in &buffer {
                let scaled = (s * i16::MAX as f32) as i16;
                max_i16 = max_i16.max(scaled);
                min_i16 = min_i16.min(scaled);
                max_abs = max_abs.max(s.abs());
            }
        }

        assert!(max_abs <= 0.9996, "mix exceeded headroom: {max_abs}");
        assert!(max_i16 < i16::MAX, "scaled samples hit i16::MAX");
        assert!(min_i16 > i16::MIN, "scaled samples hit i16::MIN");
    }

    /// PSID with the speed bit set: player polls CIA1 Timer A underflow and
    /// drives `play()` itself. Verifies the "2x speed" tune family no longer
    /// runs at 50Hz when the tune asked for a faster rate.
    #[test]
    fn psid_cia_fixture_play_is_polled_at_cia_rate() {
        let sid = SidFile::psid_cia_test_fixture();
        assert!(sid.uses_cia_timing(1));
        let mut player = SidEngine::new(sid, 1, 44_100, FAST).expect("PSID-CIA player init");

        const COUNTER_ADDR: u16 = 0x0400;
        assert_eq!(player.cpu.memory.ram_byte(COUNTER_ADDR), 0);

        let mut buffer = vec![[0.0; 2]; 1024];
        player.render(&mut buffer).expect("render");

        assert!(
            player.cpu.memory.ram_byte(COUNTER_ADDR) > 0,
            "play() was not called by the CIA-poll path"
        );
    }

    #[test]
    fn psid_iomap_banks_out_kernal_for_high_init() {
        assert_eq!(psid_iomap(0x1000), 0x37, "low memory: defaults stay");
        assert_eq!(psid_iomap(0xA000), 0x36, "BASIC ROM area: BASIC out");
        assert_eq!(psid_iomap(0xC000), 0x35, "between ROMs: both ROMs out");
        assert_eq!(psid_iomap(0xD400), 0x34, "I/O area: I/O out");
        assert_eq!(
            psid_iomap(0xF900),
            0x35,
            "KERNAL ROM area: KERNAL out, I/O in"
        );
    }

    /// Regression for tunes loaded into the KERNAL ROM area (e.g. Daglish's
    /// Cobra at $F100). The KERNAL stub returns RTS for any address it covers,
    /// so without `iomap` banking the init routine would return immediately
    /// without writing any SID register.
    #[test]
    fn psid_kernal_area_fixture_runs_init_from_ram() {
        let sid = SidFile::psid_kernal_area_fixture();
        let player = SidEngine::new(sid, 1, 44_100, FAST).expect("player init");

        // Init wrote $0F to $D418; if KERNAL was still banked in, init would
        // have hit the stub's RTS at $F000 and the SID would still read 0.
        let state = first_sid!(player).read_state();
        assert_eq!(
            state.sid_register[0x18], 0x0F,
            "init didn't reach SID volume"
        );
    }

    /// CIA Timer A drives the IRQ; the handler increments `$0400`. After a single
    /// audio buffer fill, the counter must be non-zero — proves both that init's
    /// IRQ-vector install survived and that mos6502 is fetching `$FFFE/$FFFF`
    /// through the KERNAL stub.
    #[test]
    fn rsid_fixture_handler_runs_via_cia_irq() {
        let sid = SidFile::rsid_test_fixture();
        assert!(sid.is_interrupt_driven(), "fixture must be RSID");

        let mut player = SidEngine::new(sid, 1, 44_100, FAST).expect("RSID player init");

        const COUNTER_ADDR: u16 = 0x0400;
        assert_eq!(player.cpu.memory.ram_byte(COUNTER_ADDR), 0);

        // ~22000 CPU cycles per fill, latch=1024, so the handler should fire ~20×.
        let mut buffer = vec![[0.0; 2]; 1024];
        player.render(&mut buffer).expect("render");

        assert!(
            player.cpu.memory.ram_byte(COUNTER_ADDR) > 0,
            "CIA1 IRQ handler did not run during render"
        );
    }

    /// Real machines start tunes with interrupts enabled, and some RSID files
    /// count on it by never executing SEI or CLI themselves.
    #[test]
    fn rsid_init_that_leaves_interrupts_alone_gets_them() {
        const SEI: u8 = 0x78;
        const CLI: u8 = 0x58;
        const NOP: u8 = 0xEA;
        const COUNTER_ADDR: u16 = 0x0400;
        let mut sid = SidFile::rsid_test_fixture();
        for opcode in [SEI, CLI] {
            let at = sid.data.iter().position(|byte| *byte == opcode);
            sid.data[at.expect("fixture has it")] = NOP;
        }

        let mut player = SidEngine::new(sid, 1, 44_100, FAST).expect("RSID player init");
        player.render(&mut [[0.0; 2]; 1024]).expect("render");
        assert!(player.cpu.memory.ram_byte(COUNTER_ADDR) > 0);
    }
}
