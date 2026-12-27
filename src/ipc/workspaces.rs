//! The small i3 IPC subset used by Waybar's sway/workspaces module.
//! Accept only numbered workspace switches. All state comes from PickleDE.

use super::{ControlReader, ControlWriter, Message, watch_connected};
use calloop::channel;
use serde_json::{Value, json};
use std::{
    io::{self, BufReader, Read, Write},
    os::unix::net::UnixStream,
    sync::{Arc, mpsc},
    time::Duration,
};

const COMMAND: u32 = 0;
const GET_WORKSPACES: u32 = 1;
const SUBSCRIBE: u32 = 2;
const GET_TREE: u32 = 4;
const WORKSPACE_EVENT: u32 = 1 << 31;
const WINDOW_EVENT: u32 = WORKSPACE_EVENT | 3;
const SUBSCRIBED: &[u8] = br#"{"success": true}"#;

fn send(stream: &UnixStream, kind: u32, body: &[u8]) -> io::Result<()> {
    let mut out = ControlWriter::new(stream);
    out.write_all(b"i3-ipc")?;
    out.write_all(&(body.len() as u32).to_ne_bytes())?;
    out.write_all(&kind.to_ne_bytes())?;
    out.write_all(body)
}

fn target(command: &str) -> Option<u8> {
    let mut words = command.split_ascii_whitespace();
    if words.next()? != "workspace" {
        return None;
    }
    let mut id = words.next()?;
    if id == "--no-auto-back-and-forth" {
        id = words.next()?;
    }
    let id = id
        .strip_prefix('"')
        .and_then(|v| v.strip_suffix('"'))
        .unwrap_or(id);
    let n = if id == "0" { 10 } else { id.parse().ok()? };
    (words.next().is_none() && (1..=10).contains(&n)).then_some(n)
}

fn label(id: &Value) -> String {
    if id == 10 { "0".into() } else { id.to_string() }
}

fn buttons(state: &Value, kind: u32) -> io::Result<Vec<u8>> {
    let mut result = Vec::new();
    if let Some(spaces) = state["workspaces"].as_array() {
        for space in spaces {
            let urgent = space["urgent"] == true;
            if space["visible"] == true || !space["focus"].is_null() || urgent {
                let id = &space["id"];
                result.push(json!({
                    "num":id, "name":label(id), "visible":space["visible"],
                    "focused":id == &state["active"], "urgent":urgent, "output":format!("HEADLESS-{}", space["output"])
                }));
            }
        }
    }
    if kind == GET_TREE {
        // Waybar 0.15 reads the same buttons from output nodes. Omit titles and app metadata.
        let mut outputs = Vec::new();
        let mut focus = Vec::new();
        for output in state["outputs"].as_array().into_iter().flatten() {
            let name = format!("HEADLESS-{}", output["id"]);
            let mut nodes = Vec::new();
            let mut visible = Vec::new();
            for item in result.iter().filter(|item| item["output"] == name) {
                let mut node = item.clone();
                let id = 100 + item["num"].as_u64().unwrap_or_default();
                if item["focused"] == true {
                    focus.push(output["id"].clone());
                }
                if item["visible"] == true {
                    visible.push(id);
                }
                node["type"] = "workspace".into();
                node["id"] = id.into();
                node["nodes"] = json!([]);
                node["floating_nodes"] = json!([]);
                nodes.push(node);
            }
            outputs.push(json!({
                "id":output["id"], "type":"output", "name":name, "nodes":nodes,
                "current_workspace":label(&output["workspace"]), "focus":visible
            }));
        }
        return Ok(serde_json::to_vec(&json!({
            "type":"root", "name":"root", "id":0, "nodes":outputs, "focus":focus
        }))?);
    }
    Ok(serde_json::to_vec(&result)?)
}

fn focused(state: &Value) -> Option<u64> {
    let active = state["active"].as_u64()?.checked_sub(1)? as usize;
    state["workspaces"][active]["focus"].as_u64()
}

// Waybar 0.15 sends a second subscription on the event connection. Older builds never send it.
fn wait_for_update(
    stream: &UnixStream,
    input: &mut BufReader<ControlReader<'_>>,
    pipe: &io::PipeReader,
    windows: &mut bool,
) -> io::Result<bool> {
    use smithay::reexports::rustix::{
        event::{PollFd, PollFlags, poll},
        io::Errno,
    };
    if !*windows {
        let mut fds = [
            PollFd::new(pipe, PollFlags::IN),
            PollFd::new(stream, PollFlags::IN),
        ];
        while input.buffer().is_empty() {
            match poll(&mut fds, None) {
                Err(Errno::INTR) => continue,
                Err(e) => return Err(e.into()),
                Ok(_) if fds[1].revents().is_empty() => return Ok(true),
                Ok(_) if !fds[1].revents().contains(PollFlags::IN) => return Ok(false),
                Ok(_) => break,
            }
        }
        input.get_mut().begin_message(true);
        let mut header = [0; 14];
        if input.read(&mut header[..1])? == 0 {
            return Ok(false);
        }
        input.read_exact(&mut header[1..])?;
        let len = u32::from_ne_bytes(header[6..10].try_into().unwrap()) as usize;
        if &header[..6] != b"i3-ipc" || header[10..] != SUBSCRIBE.to_ne_bytes() || len > 256 {
            return Ok(false);
        }
        let mut data = [0; 256];
        input.read_exact(&mut data[..len])?;
        if serde_json::from_slice::<Value>(&data[..len])? != json!(["window"]) {
            return Ok(false);
        }
        send(stream, SUBSCRIBE, SUBSCRIBED)?;
        *windows = true;
    }
    watch_connected(pipe, stream)
}

pub(super) fn serve(
    stream: &UnixStream,
    mut input: BufReader<ControlReader<'_>>,
    tx: channel::SyncSender<Message>,
) -> io::Result<()> {
    // Waybar uses separate command and event connections. Idle connections sleep indefinitely.
    let live = Arc::new(());
    let mut payload = [0u8; 256];
    loop {
        let mut word = [0; 4];
        input.read_exact(&mut word)?;
        let length = u32::from_ne_bytes(word) as usize;
        input.read_exact(&mut word)?;
        let kind = u32::from_ne_bytes(word);
        let Some(body) = payload.get_mut(..length) else {
            return Ok(());
        };
        input.read_exact(body)?;
        let mut updates = None;
        let mut ready = None;
        let command = match kind {
            GET_WORKSPACES | GET_TREE if body.is_empty() => "watch desktop".to_owned(),
            COMMAND => {
                let Some(id) = std::str::from_utf8(body).ok().and_then(target) else {
                    return send(stream, kind, br#"[{"success":false}]"#);
                };
                format!("workspace {id}")
            }
            SUBSCRIBE if serde_json::from_slice::<Value>(body)? == json!(["workspace"]) => {
                let (read, write) = io::pipe()?;
                smithay::reexports::rustix::io::ioctl_fionbio(&write, true)?;
                updates = Some(read);
                ready = Some(write);
                "watch desktop".to_owned()
            }
            _ => return Ok(()),
        };
        let (sender, replies) = mpsc::sync_channel(4);
        tx.try_send(Message::Text(command, sender, Arc::downgrade(&live), ready))
            .map_err(|_| io::Error::other("busy"))?;
        let receive = || {
            replies
                .recv_timeout(Duration::from_secs(5))
                .map_err(io::Error::other)
        };
        let first = receive()?;
        if let Some(mut pipe) = updates {
            let result = (|| {
                let state = serde_json::from_str(&first)?;
                let mut previous = buttons(&state, GET_WORKSPACES)?;
                let mut focus = focused(&state);
                let mut windows = false;
                // Waybar 0.9 compares this payload literally, including the space.
                send(stream, kind, SUBSCRIBED)?;
                while wait_for_update(stream, &mut input, &pipe, &mut windows)?
                    && pipe.read(&mut [0])? != 0
                {
                    let state = serde_json::from_str(&receive()?)?;
                    let current = buttons(&state, GET_WORKSPACES)?;
                    let next = focused(&state);
                    if current != previous {
                        send(stream, WORKSPACE_EVENT, br#"{"change":"focus"}"#)?;
                        previous = current;
                    } else if windows && focus != next {
                        let event = json!({"change":"focus", "container":{"id":next}});
                        send(stream, WINDOW_EVENT, &serde_json::to_vec(&event)?)?;
                    }
                    focus = next;
                }
                Ok(())
            })();
            drop(live);
            let _ = tx.try_send(Message::WatchClosed);
            return result;
        }
        if kind == COMMAND {
            let status = json!([{"success": first.as_str() == "ok"}]);
            send(stream, kind, &serde_json::to_vec(&status)?)?;
        } else {
            send(
                stream,
                kind,
                &buttons(&serde_json::from_str(&first)?, kind)?,
            )?;
        }
        let buffered = !input.buffer().is_empty();
        input.get_mut().begin_message(buffered);
        let mut magic = [0; 6];
        input.read_exact(&mut magic)?;
        if &magic != b"i3-ipc" {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_tree_groups_buttons_and_hides_window_metadata() {
        let snapshot = json!({"active":2, "outputs":[{"id":1,"workspace":2},{"id":2,"workspace":3}],
            "workspaces":[
                {"id":1,"output":1,"visible":false,"focus":4,"urgent":true},
                {"id":2,"output":1,"visible":true,"focus":8},
                {"id":3,"output":2,"visible":true,"focus":null},
                {"id":4,"output":2,"visible":false,"focus":null}
            ], "windows":[{"title":"private"}]});
        let data = buttons(&snapshot, GET_TREE).unwrap();
        let tree: Value = serde_json::from_slice(&data).unwrap();
        assert_eq!(tree["focus"], json!([1]));
        assert_eq!(tree["nodes"][0]["current_workspace"], "2");
        assert_eq!(tree["nodes"][0]["nodes"][0]["urgent"], true);
        assert_eq!(tree["nodes"][0]["nodes"][1]["focused"], true);
        assert_eq!(tree["nodes"][1]["nodes"].as_array().unwrap().len(), 1);
        assert_eq!(tree["nodes"][1]["nodes"][0]["name"], "3");
        assert!(!tree.to_string().contains("private"));
        let locked: Value =
            serde_json::from_slice(&buttons(&json!({"locked":true}), GET_TREE).unwrap()).unwrap();
        assert_eq!(locked["nodes"], json!([]));
    }

    #[test]
    fn waybar_can_subscribe_twice_on_one_event_socket() {
        let (mut client, server) = UnixStream::pair().unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let (tx, rx) = channel::sync_channel(2);
        let worker = std::thread::spawn(move || super::super::serve(server, tx));
        send(&client, SUBSCRIBE, br#"["workspace"]"#).unwrap();
        let Message::Text(command, replies, _, Some(mut ready)) = rx.recv().unwrap() else {
            panic!("expected a desktop subscription");
        };
        assert_eq!(command, "watch desktop");
        let event = |stream: &mut UnixStream, kind: u32| {
            let mut header = [0; 14];
            stream.read_exact(&mut header).unwrap();
            assert_eq!(&header[..6], b"i3-ipc");
            assert_eq!(header[10..], kind.to_ne_bytes());
            let mut data = vec![0; u32::from_ne_bytes(header[6..10].try_into().unwrap()) as usize];
            stream.read_exact(&mut data).unwrap();
            serde_json::from_slice::<Value>(&data).unwrap()
        };
        let status = |id| {
            Arc::new(
                json!({"active":1,"workspaces":[
                    {"id":1,"output":1,"visible":true,"focus":id}
                ]})
                .to_string(),
            )
        };
        replies.send(status(1)).unwrap();
        assert_eq!(event(&mut client, SUBSCRIBE)["success"], true);
        send(&client, SUBSCRIBE, br#"["window"]"#).unwrap();
        assert_eq!(event(&mut client, SUBSCRIBE)["success"], true);
        replies.send(status(2)).unwrap();
        ready.write_all(&[1]).unwrap();
        assert_eq!(event(&mut client, WINDOW_EVENT)["container"]["id"], 2);
        replies.send(Arc::new(r#"{"locked":true}"#.into())).unwrap();
        ready.write_all(&[1]).unwrap();
        assert_eq!(event(&mut client, WORKSPACE_EVENT)["change"], "focus");
        drop(client);
        worker.join().unwrap().unwrap();
        assert!(matches!(rx.recv(), Ok(Message::WatchClosed)));
    }

    #[test]
    fn attention_follows_the_requesting_workspace_without_changing_focus() {
        let snapshot = json!({"active": 2, "workspaces": [
            {"id":1,"output":1,"visible":false,"focus":3,"urgent":true},
            {"id":2,"output":1,"visible":true,"focus":null},
            {"id":3,"output":1,"visible":false,"focus":null}
        ]});
        let items: Value =
            serde_json::from_slice(&buttons(&snapshot, GET_WORKSPACES).unwrap()).unwrap();
        assert_eq!(items.as_array().unwrap().len(), 2);
        assert_eq!(items[0]["urgent"], true);
        assert_eq!(items[0]["focused"], false);
        assert_eq!(items[1]["urgent"], false);
        assert_eq!(items[1]["focused"], true);
    }

    #[test]
    fn only_numbered_workspace_actions_are_accepted() {
        assert_eq!(
            target(r#"workspace --no-auto-back-and-forth "10""#),
            Some(10)
        );
        assert_eq!(target("workspace 1"), Some(1));
        assert_eq!(target("workspace 0"), Some(10));
        assert_eq!(label(&json!(10)), "0");
        for invalid in [
            "exec a",
            "workspace 11",
            "workspace 2;exit",
            "workspace 1 next",
        ] {
            assert_eq!(target(invalid), None);
        }
        assert_eq!(
            buttons(&json!({"locked":true}), GET_WORKSPACES).unwrap(),
            b"[]"
        );
    }
}
