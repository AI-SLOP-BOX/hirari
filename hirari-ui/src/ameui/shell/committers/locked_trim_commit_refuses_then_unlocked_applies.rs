use crate::ameui::*;include!("click_distance.rs");
include!("commit_group_clip_move.rs");


#[cfg(test)]
mod trim_slip_lock_tests {
    use super::*;

    fn fixture() -> (HirariAmeApp, std::rc::Rc<HirariCore>, u32, i32, f32) {
        let context = ame_ui::app::StateContext::default();
        let mut app = create_app(&context, None, None);
        app.show_genesis.set(false);
        let core = app.core.clone().expect("offline engine");
        let track = core.add_audio_track();
        assert_ne!(track, 0);
        let media = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("resources/demo_audio/drums_short.wav");
        assert!(core.add_region_at_beat(track, media.to_str().unwrap(), 2.0));
        app.refresh_arrange_state(&core);
        let (clip_id, length_beats) = {
            let tracks = app.tracks.get();
            let clip = tracks
                .iter()
                .find(|item| item.id == track)
                .and_then(|item| item.clips.iter().find(|clip| !clip.midi && clip.id > 0))
                .expect("seeded audio clip must mirror");
            (clip.id, clip.length_beats)
        };
        assert!(length_beats > 0.0, "seeded clip must have a length");
        (app, core, track, clip_id, length_beats)
    }

    fn window(core: &HirariCore, track: u32, clip_id: i32) -> (f32, f32) {
        let tracks = HirariAmeApp::read_arrange_tracks(core);
        let clip = tracks
            .iter()
            .find(|item| item.id == track)
            .and_then(|item| item.clips.iter().find(|clip| clip.id == clip_id))
            .expect("clip must mirror from the engine");
        (clip.trim_start, clip.trim_end)
    }

    #[test]
    fn locked_trim_commit_refuses_then_unlocked_applies() {
        let (mut app, core, track, clip_id, length_beats) = fixture();
        let before = window(&core, track, clip_id);
        app.trim_clip = Some((track, clip_id));
        app.trim_edge = TrimEdge::Right;
        app.trim_delta_beats = -length_beats * 0.25;
        app.arrange_locked.set(true);
        app.commit_clip_trim();
        assert_eq!(
            window(&core, track, clip_id),
            before,
            "a locked trim commit must not touch the region"
        );
        app.arrange_locked.set(false);
        app.commit_clip_trim();
        let after = window(&core, track, clip_id);
        assert!(
            after.1 < before.1 - 0.1,
            "unlocked trim must shrink the window: {before:?} -> {after:?}"
        );
    }

    #[test]
    fn locked_slip_commit_refuses_then_unlocked_applies() {
        let (mut app, core, track, clip_id, length_beats) = fixture();
        let before = window(&core, track, clip_id);
        app.slip_clip = Some((track, clip_id));
        app.slip_delta_beats = length_beats * 0.25;
        app.arrange_locked.set(true);
        app.commit_clip_slip();
        assert_eq!(
            window(&core, track, clip_id),
            before,
            "a locked slip commit must not touch the region"
        );
        app.arrange_locked.set(false);
        // The seeded clip spans its whole source, so a positive slip
        // has no headroom; trim the right edge first to create some.
        app.trim_clip = Some((track, clip_id));
        app.trim_edge = TrimEdge::Right;
        app.trim_delta_beats = -length_beats * 0.5;
        app.commit_clip_trim();
        let trimmed = window(&core, track, clip_id);
        assert!(
            trimmed.1 < before.1 - 0.1,
            "setup trim must shrink the window: {before:?} -> {trimmed:?}"
        );
        app.slip_clip = Some((track, clip_id));
        app.slip_delta_beats = length_beats * 0.25;
        app.commit_clip_slip();
        let after = window(&core, track, clip_id);
        assert!(
            after.0 > trimmed.0 + 0.05,
            "unlocked slip must move the source window: {trimmed:?} -> {after:?}"
        );
    }
}
