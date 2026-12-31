//! Test-only parent compositor. Only the anonymous stdin pipe of this process can drive the seat.
use super::*;
use calloop::{LoopHandle, LoopSignal};
use smithay::{
    backend::input::{Axis, AxisSource, ButtonState, KeyState},
    input::pointer::AxisFrame,
    reexports::rustix,
};
use std::{env, io, os::unix::fs::FileTypeExt, path::PathBuf};

#[test]
#[ignore = "private input fixture for scripts/headless"]
fn private_seat() {
    let root = PathBuf::from(env::var_os("HOME").unwrap())
        .canonicalize()
        .unwrap();
    assert!(root.starts_with("/tmp") && root != std::path::Path::new("/tmp"));
    for key in ["XDG_RUNTIME_DIR", "TMPDIR", "PICKLEDE_TEST_SEAT"] {
        assert_eq!(
            root,
            PathBuf::from(env::var_os(key).unwrap())
                .canonicalize()
                .unwrap()
        );
    }
    for key in [
        "WAYLAND_DISPLAY",
        "WAYLAND_SOCKET",
        "DISPLAY",
        "SWAYSOCK",
        "PICKLEDE_SESSION",
    ] {
        assert!(env::var_os(key).is_none());
    }
    assert_eq!(env::var("LIBGL_ALWAYS_SOFTWARE").unwrap(), "1");
    assert!(
        std::fs::metadata("/proc/self/fd/0")
            .unwrap()
            .file_type()
            .is_fifo()
    );
    run_server(
        Display::new().unwrap(),
        false,
        false,
        None,
        None,
        None,
        false,
        false,
    )
    .unwrap();
}

pub(super) fn attach(
    handle: &LoopHandle<'static, (Display<ServerState>, ServerState)>,
    stop: LoopSignal,
) -> Result<(), Box<dyn std::error::Error>> {
    if env::var_os("PICKLEDE_TEST_SEAT").is_none() {
        return Ok(());
    }
    let mut pending = Vec::new();
    let stdin = io::stdin().as_fd().try_clone_to_owned()?;
    handle.insert_source(
        Generic::new(stdin, Interest::READ, Mode::Level),
        move |_, fd, (display, state)| {
            let mut bytes = [0; 1024];
            let n = rustix::io::read(fd.as_fd(), &mut bytes)?;
            if n == 0 {
                stop.stop();
                return Ok(PostAction::Remove);
            }
            for b in &bytes[..n] {
                if *b == b'\n' {
                    let line = std::str::from_utf8(&pending).unwrap();
                    event(state, line);
                    pending.clear();
                } else {
                    assert!(pending.len() < 80);
                    pending.push(*b);
                }
            }
            state.render_if_needed().map_err(io::Error::other)?;
            display.flush_clients()?;
            Ok(PostAction::Continue)
        },
    )?;
    Ok(())
}

fn event(state: &mut ServerState, line: &str) {
    let words: Vec<_> = line.split_ascii_whitespace().collect();
    let time = state.started.elapsed().as_millis() as u32;
    let num = |v: &str| v.parse::<u32>().unwrap();
    match words.as_slice() {
        ["move", x, y] => {
            let (x, y) = (num(x), num(y));
            assert!(x < output_size().0 as u32 && y < output_size().1 as u32);
            state.pointer_outside = false;
            state.pointer_motion((x as f64, y as f64).into(), time);
        }
        ["key", code, down] => {
            let key = num(code);
            assert!(key < 768);
            // Only the nested desktop under test should interpret shortcuts.
            state.keyboard.clone().input::<(), _>(
                state,
                (key + 8).into(),
                if *down == "1" {
                    KeyState::Pressed
                } else {
                    KeyState::Released
                },
                smithay::utils::SERIAL_COUNTER.next_serial(),
                time,
                |_, _, _| smithay::input::keyboard::FilterResult::Forward,
            );
        }
        ["button", code, down] => state.pointer_button(
            num(code),
            if *down == "1" {
                ButtonState::Pressed
            } else {
                ButtonState::Released
            },
            time,
        ),
        ["wheel"] | ["finger"] | ["stop"] => {
            let frame = AxisFrame::new(time);
            let frame = match words[0] {
                "wheel" => frame
                    .source(AxisSource::Wheel)
                    .value(Axis::Vertical, 15.)
                    .v120(Axis::Vertical, 120),
                "finger" => frame
                    .source(AxisSource::Finger)
                    .value(Axis::Horizontal, -5.),
                _ => frame.source(AxisSource::Finger).stop(Axis::Horizontal),
            };
            let pointer = state.pointer.clone();
            pointer.axis(state, frame);
            pointer.frame(state);
        }
        _ => panic!("unknown private seat input {line}"),
    }
}
