// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Mikael Lund

//! Getting files from an anonymous FTP server.

use retro_catalog::address::decode;
use std::io::{self, Read};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;
use suppaftp::types::{FileType, Mode};
use suppaftp::{FtpError, FtpStream};

const PORT: u16 = 21;
const USER: &str = "anonymous";
/// How refusals for good start, whatever the rest of the code.
const PERMANENT: &[u8] = b"5";

/// Far above any archive with music, but keeps a misbehaving server from filling the
/// memory.
const LARGEST: u64 = 64 * 1024 * 1024;

struct Limits {
    /// For each step, not for the whole file.
    patience: Duration,
    largest: u64,
}

/// The file at `address`, which comes after the `ftp://` of a URL. The server may take
/// `patience` for each step.
pub fn download(address: &str, patience: Duration) -> io::Result<Vec<u8>> {
    let largest = LARGEST;
    download_within(&Limits { patience, largest }, address)
}

fn download_within(limits: &Limits, address: &str) -> io::Result<Vec<u8>> {
    let (server, path) = parse(address).ok_or(io::ErrorKind::InvalidInput)?;
    let addresses: Vec<_> = server.to_socket_addrs()?.collect();
    let attempt = || get(limits, &addresses, &path);
    // Servers stall now and then, which a new connection cures.
    attempt()
        .or_else(|why| if is_final(&why) { Err(why) } else { attempt() })
        .map_err(no_answer)
}

/// The server with its port, and the path on it, unless that could end a command and
/// start another. We are always anonymous, so an address with a user is not for us.
fn parse(address: &str) -> Option<((&str, u16), String)> {
    let (server, path) = address.split_at(address.find('/')?);
    let path = decode(path)?;
    let with_port =
        (server.rsplit_once(':')).and_then(|(host, port)| Some((host, port.parse().ok()?)));
    let (host, port) = with_port.unwrap_or((server, PORT));
    let is_bad = |text: &str| text.contains(char::is_control);
    if host.contains('@') || is_bad(host) || is_bad(&path) {
        return None;
    }
    // URLs have these around the colons of IPv6.
    Some(((host.trim_matches(['[', ']']), port), path))
}

/// As an error of the system's, which tells whether the server was silent.
fn no_answer(why: FtpError) -> io::Error {
    use io::ErrorKind::{TimedOut, WouldBlock};
    match why {
        // Which of them, depends on the system.
        FtpError::ConnectionError(why) if matches!(why.kind(), TimedOut | WouldBlock) => {
            io::Error::new(TimedOut, why)
        }
        _ => io::Error::other(why),
    }
}

/// Whether asking again would only give the same answer.
fn is_final(why: &FtpError) -> bool {
    match why {
        FtpError::UnexpectedResponse(response) => response.body.starts_with(PERMANENT),
        FtpError::ConnectionError(why) => why.kind() == io::ErrorKind::FileTooLarge,
        _ => false,
    }
}

fn get(limits: &Limits, addresses: &[SocketAddr], path: &str) -> Result<Vec<u8>, FtpError> {
    let patience = limits.patience;
    // Files come through connections of their own, which could stall as well.
    let control = connect(addresses, patience)?;
    let mode = passive_mode(&control);
    let mut stream = FtpStream::connect_with_stream(control)?
        .passive_stream_builder(move |address| connect(&[address], patience));
    stream.set_mode(mode);
    // Files come from the same host, whatever a server says: behind a router it may only
    // know its private address, and it has no business sending us elsewhere.
    stream.set_passive_nat_workaround(true);
    stream.login(USER, USER)?;
    stream.transfer_type(FileType::Binary)?;
    let size = size(&mut stream, path)?;
    let bytes = stream.retr(path, |file| read_up_to(limits.largest, file))?;
    if size.is_some_and(|size| size != bytes.len()) {
        // An archive cut between two files looks complete.
        let why = io::ErrorKind::UnexpectedEof.into();
        return Err(FtpError::ConnectionError(why));
    }
    Ok(bytes)
}

/// How large the file at `path` is, if the server can tell. If there is no such
/// file, asking for it gives a better reason.
fn size(stream: &mut FtpStream, path: &str) -> Result<Option<usize>, FtpError> {
    match stream.size(path) {
        Ok(size) => Ok(Some(size)),
        Err(FtpError::UnexpectedResponse(_)) => Ok(None),
        Err(why) => Err(why),
    }
}

/// Plain passive mode has no room for an IPv6 address.
fn passive_mode(control: &TcpStream) -> Mode {
    match control.peer_addr() {
        Ok(address) if address.is_ipv6() => Mode::ExtendedPassive,
        _ => Mode::Passive,
    }
}

/// A connection to the first of `addresses` that answers.
fn connect(addresses: &[SocketAddr], patience: Duration) -> Result<TcpStream, FtpError> {
    let mut result = Err(io::ErrorKind::NotFound.into());
    for address in addresses {
        result = TcpStream::connect_timeout(address, patience);
        if result.is_ok() {
            break;
        }
    }
    result
        .and_then(|stream| {
            stream.set_read_timeout(Some(patience))?;
            stream.set_write_timeout(Some(patience))?;
            Ok(stream)
        })
        .map_err(FtpError::ConnectionError)
}

fn read_up_to(largest: u64, file: &mut dyn Read) -> Result<Vec<u8>, FtpError> {
    let mut bytes = Vec::new();
    // One more byte tells too large from just right.
    file.take(largest + 1)
        .read_to_end(&mut bytes)
        .map_err(FtpError::ConnectionError)?;
    if bytes.len() as u64 > largest {
        let why = io::ErrorKind::FileTooLarge.into();
        return Err(FtpError::ConnectionError(why));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::thread;

    /// What a connection does when asked for a file.
    enum Reply {
        Send(&'static [u8]),
        Refuse(&'static str),
        /// Hangs up halfway.
        Drop,
        /// Never gets to the end.
        Stall,
        /// Claims to be done halfway.
        Cut,
        /// Like `Send`, from a server that cannot tell sizes.
        SendUnsized(&'static [u8]),
    }
    use Reply::{Cut, Drop, Refuse, Send, SendUnsized, Stall};

    const PATH: &str = "/pub/a file.lha";
    /// The same, escaped.
    const ESCAPED: &str = "/pub/a%20file.lha";
    const MISSING: &str = "550 No such file";
    const FITS: &[u8] = b"12345678";
    const TOO_LARGE: &[u8] = b"123456789";
    const TEST_LIMITS: Limits = Limits {
        patience: Duration::from_millis(300),
        largest: FITS.len() as u64,
    };

    /// A server with one connection for each of `replies`, then gone.
    fn server(replies: Vec<Reply>) -> SocketAddr {
        server_at("127.0.0.1", replies)
    }

    fn server_at(host: &str, replies: Vec<Reply>) -> SocketAddr {
        let listener = TcpListener::bind((host, 0)).unwrap();
        let address = listener.local_addr().unwrap();
        thread::spawn(move || {
            for reply in replies {
                let (control, _) = listener.accept().unwrap();
                // Clients may hang up at any time.
                let _ = serve(control, &reply);
            }
        });
        address
    }

    fn serve(mut control: TcpStream, reply: &Reply) -> io::Result<()> {
        let host = control.local_addr()?.ip();
        let data = TcpListener::bind((host, 0))?;
        let port = data.local_addr()?.port();
        let extended = format!("229 Extended (|||{port}|)");
        let [high, low] = port.to_be_bytes();
        // Not where it is, but only the port should count.
        let passive = format!("227 Passive (192,0,2,1,{high},{low})");
        let lines = BufReader::new(control.try_clone()?).lines();
        writeln!(control, "220 Hello\r")?;
        for line in lines {
            let line = line?;
            let size = match reply {
                Send(bytes) => format!("213 {}", bytes.len()),
                Cut => format!("213 {}", FITS.len()),
                _ => "500 What?".into(),
            };
            let answer = match line.split_once(' ').unwrap_or((&line, "")) {
                ("USER", "anonymous") => "331 Password?",
                ("PASS", _) => "230 Welcome",
                ("TYPE", "I") => "200 Binary",
                ("PASV", _) if host.is_ipv4() => &passive,
                ("EPSV", _) => &extended,
                ("SIZE", PATH) => &size,
                ("RETR", PATH) => return send(control, &data, reply),
                _ => "500 What?",
            };
            writeln!(control, "{answer}\r")?;
        }
        Ok(())
    }

    fn send(mut control: TcpStream, data: &TcpListener, reply: &Reply) -> io::Result<()> {
        if let Refuse(why) = reply {
            return writeln!(control, "{why}\r");
        }
        let (mut data, _) = data.accept()?;
        writeln!(control, "150 Here it comes\r")?;
        match reply {
            Send(bytes) | SendUnsized(bytes) => {
                data.write_all(bytes)?;
                drop(data);
                writeln!(control, "226 Done\r")
            }
            Cut => {
                data.write_all(&FITS[..1])?;
                drop(data);
                writeln!(control, "226 Done\r")
            }
            Stall => {
                data.write_all(&FITS[..1])?;
                control.read_to_end(&mut vec![]).map(drop)
            }
            _ => data.write_all(&FITS[..1]),
        }
    }

    macro_rules! download_tests {
        ($($name:ident: $replies:expr => $expected:expr,)*) => {
            $(
                #[test]
                fn $name() {
                    let server = server($replies.into());
                    let got = download_within(&TEST_LIMITS, &format!("{server}{ESCAPED}"));
                    assert_eq!(got.ok().as_deref(), $expected);
                }
            )*
        };
    }

    // Invariant: refusals are final, anything else gets a second chance.
    // Invariant: a download never exceeds its limit.
    download_tests! {
        sends_the_file: [Send(FITS)] => Some(FITS),
        sends_an_empty_file: [Send(b"")] => Some(b"".as_slice()),
        refusal_is_final: [Refuse(MISSING), Send(FITS)] => None,
        // A code that is in no standard.
        odd_refusal_is_final: [Refuse("554 Not today"), Send(FITS)] => None,
        tries_again_when_busy: [Refuse("450 Busy"), Send(FITS)] => Some(FITS),
        tries_again_after_a_drop: [Drop, Send(FITS)] => Some(FITS),
        tries_again_after_a_stall: [Stall, Send(FITS)] => Some(FITS),
        tries_again_after_a_cut: [Cut, Send(FITS)] => Some(FITS),
        never_gives_a_cut_file: [Cut, Cut] => None,
        sizes_are_optional: [SendUnsized(FITS)] => Some(FITS),
        gives_up_in_the_end: [Drop, Drop, Send(FITS)] => None,
        too_large_is_final: [Send(TOO_LARGE), Send(FITS)] => None,
    }

    #[test]
    fn refusal_says_why() {
        let address = format!("{}{PATH}", server(vec![Refuse(MISSING)]));
        let why = download_within(&TEST_LIMITS, &address).unwrap_err();
        assert!(why.to_string().contains("No such file"), "{why}");
        assert_ne!(why.kind(), io::ErrorKind::TimedOut);
    }

    // Tells others that there is no use in asking for more.
    #[test]
    fn silence_is_told_from_other_problems() {
        for (replies, is_silent) in [(vec![Stall, Stall], true), (vec![Send(TOO_LARGE)], false)] {
            let address = format!("{}{PATH}", server(replies));
            let why = download_within(&TEST_LIMITS, &address).unwrap_err();
            assert_eq!(why.kind() == io::ErrorKind::TimedOut, is_silent, "{why}");
        }
    }

    #[test]
    fn whole_addresses_can_be_read() {
        let url = format!("ftp://{}{ESCAPED}", server(vec![Send(FITS)]));
        assert_eq!(crate::collection::read(&url).unwrap(), FITS);
    }

    macro_rules! address_tests {
        ($($name:ident: $address:expr => $expected:expr,)*) => {
            $(
                #[test]
                fn $name() {
                    let expected: Option<((&str, u16), &str)> = $expected;
                    let expected = expected.map(|(server, path)| (server, path.to_string()));
                    assert_eq!(parse($address), expected);
                }
            )*
        };
    }

    // Invariant: no address adds commands, or says who we are.
    address_tests! {
        plain: "example.org/a/b" => Some((("example.org", PORT), "/a/b")),
        with_a_port: "example.org:2121/a" => Some((("example.org", 2121), "/a")),
        with_ipv6: "[::1]/a" => Some((("::1", PORT), "/a")),
        with_ipv6_and_port: "[::1]:2121/a" => Some((("::1", 2121), "/a")),
        colons_and_at_signs_in_paths: "example.org/DH0:a@b" => Some((("example.org", PORT), "/DH0:a@b")),
        accents: "example.org/%C3%A9" => Some((("example.org", PORT), "/\u{e9}")),
        without_a_path: "example.org" => None,
        with_a_user: "me:secret@example.org/a" => None,
        with_a_line_break: "example.org/a%0D%0ADELE%20b" => None,
        with_a_plain_line_break: "example.org/a\r\nDELE b" => None,
        with_a_line_break_in_the_name: "example.org\n/a" => None,
        with_a_zero: "example.org/a%00" => None,
        with_a_bad_escape: "example.org/100%" => None,
    }

    #[test]
    fn works_over_ipv6() {
        let address = format!("{}{PATH}", server_at("::1", vec![Send(FITS)]));
        assert_eq!(download_within(&TEST_LIMITS, &address).unwrap(), FITS);
    }
}
