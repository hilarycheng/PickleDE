use smithay::reexports::rustix::net::{
    self, AddressFamily, SocketAddrUnix, SocketFlags, SocketType,
};
use std::{io, os::unix::net::UnixStream, path::Path};

// A full queue must return to the harness's startup deadline and child checks.
pub fn probe(path: &Path) -> io::Result<UnixStream> {
    let stream = UnixStream::from(net::socket_with(
        AddressFamily::UNIX,
        SocketType::STREAM,
        SocketFlags::CLOEXEC | SocketFlags::NONBLOCK,
        None,
    )?);
    net::connect(&stream, &SocketAddrUnix::new(path)?)?;
    stream.set_nonblocking(false)?;
    Ok(stream)
}
