use super::{Display, ServerState};
use crate::{
    space::{Space, parse},
    tree::{Mode, Rect},
};
use std::collections::BTreeSet;

fn apply(space: &mut Space, command: &str, area: Rect) {
    space
        .apply(
            parse(&command.split_whitespace().collect::<Vec<_>>()).unwrap(),
            area,
        )
        .unwrap();
}

fn tiled(space: &Space, area: Rect, expected: &[u64]) {
    let scene = space.scene(area);
    let mut ids = BTreeSet::new();
    let mut pixels = 0;
    for (i, (id, rect)) in scene.windows.iter().enumerate() {
        assert!(ids.insert(*id));
        assert!(area.contains_rect(*rect));
        assert!(rect.size.w > 0 && rect.size.h > 0);
        pixels += rect.size.w * rect.size.h;
        for (_, other) in &scene.windows[..i] {
            assert!(!rect.overlaps(*other));
        }
    }
    assert_eq!(ids, expected.iter().copied().collect());
    assert_eq!(pixels, area.size.w * area.size.h);
    assert!(space.focus.is_some_and(|id| ids.contains(&id)));
}

#[test]
fn nested_splits_cover_odd_and_even_outputs_after_resize_float_and_close() {
    for (width, height) in [(1280, 720), (1365, 767), (1920, 1080)] {
        let area = Rect::new((0, 0).into(), (width, height).into());
        let mut s = Space::default();
        s.insert(1);
        apply(&mut s, "split horizontal", area);
        s.insert(2);
        apply(&mut s, "split vertical", area);
        s.insert(3);
        tiled(&s, area, &[1, 2, 3]);
        let before = s.scene(area).windows;
        apply(&mut s, "resize up 41", area);
        tiled(&s, area, &[1, 2, 3]);
        let resized = s.scene(area).windows;
        assert_eq!(resized[0], before[0]);
        assert_eq!(resized[2].1.size.h, before[2].1.size.h + 41);
        apply(&mut s, "fullscreen", area);
        assert_eq!(s.scene(area).windows, [(3, area)]);
        apply(&mut s, "fullscreen", area);
        assert_eq!(s.scene(area).windows, resized);
        apply(&mut s, "floating", area);
        assert!(s.floating(3));
        apply(&mut s, "scratchpad hide", area);
        tiled(&s, area, &[1, 2]);
        apply(&mut s, "scratchpad show", area);
        assert_eq!(s.focus, Some(3));
        assert!(s.floating(3));
        apply(&mut s, "floating", area);
        tiled(&s, area, &[1, 2, 3]);
        s.remove(2);
        tiled(&s, area, &[1, 3]);
        s.remove(3);
        tiled(&s, area, &[1]);
        s.remove(1);
        assert!(s.focus.is_none() && s.fullscreen.is_none() && s.scene(area).windows.is_empty());
    }
}

#[test]
fn decks_restore_each_workspaces_focus_and_layout_across_output_changes() {
    let d = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&d.handle()).unwrap();
    let area = Rect::from_size((1280, 720).into());
    for ws in 0..10 {
        let space = &mut state.desktop.spaces[ws];
        space.set_default_layout(if ws % 2 == 0 {
            Mode::Tabbed
        } else {
            Mode::Stacked
        });
        space.insert(ws as u64 * 2 + 1);
        space.insert(ws as u64 * 2 + 2);
        space.select(ws as u64 * 2 + 1);
    }
    for count in [4, 2, 1, 3, 4, 1] {
        state.outputs(count, count == 3).unwrap();
        let desktop = &mut state.desktop;
        for ws in (0..10).rev() {
            desktop.switch(ws);
            desktop.move_workspace(ws, ws % count);
            assert_eq!(desktop.visible.iter().collect::<BTreeSet<_>>().len(), count);
            for (head, &visible) in desktop.visible.iter().enumerate() {
                assert_eq!(desktop.assigned[visible], head);
            }
            assert!(desktop.assigned.iter().all(|&head| head < count));
            assert_eq!(desktop.visible[ws % count], ws);
            let space = desktop.current();
            let scene = space.scene(area);
            assert_eq!(scene.headers.len(), 2);
            assert_eq!(scene.windows.len(), 1);
            assert_eq!(scene.windows[0].0, ws as u64 * 2 + 1);
            assert_eq!(space.focus, Some(scene.windows[0].0));
            assert_eq!(
                scene.windows[0].1.loc.y,
                space.tab_height() * if ws % 2 == 0 { 1 } else { 2 }
            );
            for id in 1..=20 {
                assert_eq!(desktop.locate(id), Some((id as usize - 1) / 2));
                assert_eq!(desktop.spaces.iter().filter(|s| s.contains(id)).count(), 1);
            }
        }
    }
}

#[test]
fn invalid_destinations_and_stale_focus_requests_leave_the_tree_unchanged() {
    let d = Display::<ServerState>::new().unwrap();
    let mut state = ServerState::new(&d.handle()).unwrap();
    state.place_app(1, "editor".into(), None, None, None, None);
    state.place_app(2, "terminal".into(), None, None, None, None);
    let area = Rect::from_size((1280, 720).into());
    let before = state.desktop.current().scene(area).windows;
    for command in [
        "workspace 11",
        "move workspace 11",
        "workspace output 5",
        "move output 2",
        "focus window 99",
        "outputs 5",
    ] {
        assert!(state.command(command).is_err(), "{command}");
        assert_eq!(state.desktop.current().scene(area).windows, before);
        assert_eq!(state.desktop.current().focus, Some(2));
        assert_eq!(state.desktop.active, 0);
    }
}
