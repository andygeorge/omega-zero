use omega_gfx::{Canvas, Filter, WHOLE_TEXTURE};
use omega_store::Platform;
use omega_zero::video_mode::{screen_on, source_rect, VideoMode};

const PLATFORMS: [Platform; 3] = [Platform::Gba, Platform::Gb, Platform::Gbc];
const MODES: [VideoMode; 3] = [VideoMode::Actual, VideoMode::Aspect, VideoMode::Stretch];

fn area(r: [f32; 4], c: Canvas) -> f32 {
    let w = (r[0] + r[2]).min(c.w as f32) - r[0].max(0.0);
    let h = (r[1] + r[3]).min(c.h as f32) - r[1].max(0.0);
    w.max(0.0) * h.max(0.0)
}

const GB_WINDOW: [f32; 4] = [40.0 / 240.0, 8.0 / 160.0, 160.0 / 240.0, 144.0 / 160.0];

/// Whether `mode` draws `platform`'s picture in its own 10:9 shape, sharp under the mask, with
/// some of the frame's border beside it.
fn keeps_its_shape(platform: Platform, mode: VideoMode) -> bool {
    matches!(platform, Platform::Gb | Platform::Gbc) && mode == VideoMode::Aspect
}

#[test]
fn on_720x480_every_view_is_the_whole_canvas() {
    for platform in PLATFORMS {
        for mode in MODES {
            let s = screen_on(Canvas::WIDE, platform, mode);
            assert_eq!(
                s.view.rect,
                [0.0, 0.0, 720.0, 480.0],
                "{platform:?} {mode:?}"
            );
            if !keeps_its_shape(platform, mode) {
                assert_eq!(s.view.uv, source_rect(platform, mode));
                assert_eq!(s.view.filter, Filter::Lcd3x);
            }
            assert_eq!(s.still.uv, WHOLE_TEXTURE);
            assert!(
                s.bands.is_empty(),
                "{platform:?} {mode:?} left {:?}",
                s.bands
            );
        }
    }
}

#[test]
fn a_handheld_s_game_and_its_still_are_under_the_mask_at_every_size_on_every_canvas() {
    for c in Canvas::ALL {
        for platform in PLATFORMS {
            for mode in MODES {
                let s = screen_on(c, platform, mode);
                for (what, view) in [("picture", s.view), ("still", s.still)] {
                    assert_ne!(
                        view.filter,
                        Filter::Sharp,
                        "{}x{} {platform:?} {mode:?}: the {what} has no mask",
                        c.w,
                        c.h
                    );
                    let [_, _, w, h] = view.rect;
                    let scale = (w / (view.uv[2] * 240.0), h / (view.uv[3] * 160.0));
                    if scale == (3.0, 3.0) {
                        assert_eq!(
                            view.filter,
                            Filter::Lcd3x,
                            "{}x{} {platform:?} {mode:?}: the {what} at 3x is not in the cells",
                            c.w,
                            c.h
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn on_640x480_a_gba_game_fills_the_width_from_the_top_over_a_bezel() {
    for mode in MODES {
        let s = screen_on(Canvas::FOUR_THREE, Platform::Gba, mode);
        assert_eq!(s.view.rect, [0.0, 0.0, 640.0, 427.0]);
        assert_eq!(s.view.uv, WHOLE_TEXTURE);
        assert_eq!(
            s.view.filter,
            Filter::LcdSharp,
            "8/3 is no scale for the 3x mask's own shader"
        );
        assert_eq!(s.still, s.view);
        assert_eq!(s.bands, vec![[0.0, 427.0, 640.0, 53.0]]);
    }
}

#[test]
fn on_640x480_a_game_boy_game_stays_at_3x_through_the_mask() {
    for platform in [Platform::Gb, Platform::Gbc] {
        let s = screen_on(Canvas::FOUR_THREE, platform, VideoMode::Actual);
        assert_eq!(s.view.filter, Filter::Lcd3x);
        assert_eq!(s.view.uv, WHOLE_TEXTURE);
        let [x, y, w, h] = s.view.rect;
        assert_eq!((w, h), (720.0, 480.0), "not 3x");
        let picture = (x + 40.0 * 3.0, y + 8.0 * 3.0);
        assert_eq!(picture, (80.0, 24.0), "the 160x144 picture is not centred");
        assert!(
            s.bands.is_empty(),
            "the frame's own border covers the canvas"
        );

        let stretched = screen_on(Canvas::FOUR_THREE, platform, VideoMode::Stretch);
        assert_eq!(stretched.view.rect, [0.0, 0.0, 640.0, 480.0]);
        assert_eq!(stretched.view.uv, source_rect(platform, VideoMode::Stretch));
        assert_eq!(
            stretched.still, s.view,
            "a screenshot is shown at its own size"
        );
    }
}

#[test]
fn on_720x720_the_3x_frame_stands_above_the_middle_between_two_bands() {
    for platform in PLATFORMS {
        let s = screen_on(Canvas::SQUARE, platform, VideoMode::Actual);
        assert_eq!(s.view.rect, [0.0, 90.0, 720.0, 480.0]);
        assert_eq!(s.view.filter, Filter::Lcd3x);
        assert_eq!(
            s.bands,
            vec![[0.0, 0.0, 720.0, 90.0], [0.0, 570.0, 720.0, 150.0]]
        );
    }
}

#[test]
fn a_game_boy_game_kept_to_its_shape_is_as_tall_as_its_screen_on_every_canvas() {
    for platform in [Platform::Gb, Platform::Gbc] {
        for (c, screen, picture) in [
            (
                Canvas::FOUR_THREE,
                [0.0, 0.0, 640.0, 480.0],
                [54.0, 0.0, 533.0, 480.0],
            ),
            (
                Canvas::WIDE,
                [0.0, 0.0, 720.0, 480.0],
                [94.0, 0.0, 533.0, 480.0],
            ),
            (
                Canvas::SQUARE,
                [0.0, 90.0, 720.0, 480.0],
                [94.0, 90.0, 533.0, 480.0],
            ),
        ] {
            let s = screen_on(c, platform, VideoMode::Aspect);
            assert_eq!(
                picture_rect(platform, s.view),
                picture,
                "{platform:?} {c:?}"
            );
            let [_, _, w, h] = picture;
            assert!(
                (w / h - 160.0 / 144.0).abs() < 0.002,
                "{platform:?} {c:?}: {w}x{h} is not the Game Boy's 10:9"
            );
            assert_eq!(
                s.view.rect, screen,
                "{platform:?} {c:?}: the view is not the screen a stretched picture fills"
            );
            assert_eq!(
                s.view.filter,
                Filter::LcdSharp,
                "{platform:?} {c:?}: this is no scale for the 3x mask's own shader"
            );
            assert_eq!(
                s.still,
                screen_on(c, platform, VideoMode::Actual).still,
                "{platform:?} {c:?}: a screenshot is shown at its own size"
            );
        }
    }
}

#[test]
fn a_game_boy_game_kept_to_its_shape_has_its_frame_s_black_beside_it_not_the_console_s_body() {
    const NEAR: f32 = 1e-4;
    for c in Canvas::ALL {
        for platform in [Platform::Gb, Platform::Gbc] {
            let at = format!("{c:?} {platform:?}");
            let s = screen_on(c, platform, VideoMode::Aspect);
            let [_, py, pw, ph] = picture_rect(platform, s.view);
            for [x, y, w, h] in s.bands.iter().copied() {
                assert!(
                    y + h <= py || y >= py + ph,
                    "{at}: the band at {x},{y}, {w}x{h}, is the console's body beside the picture"
                );
            }
            assert_eq!(
                s.bands,
                screen_on(c, platform, VideoMode::Stretch).bands,
                "{at}: the screen is not the one a stretched picture fills"
            );

            // what the view shows beside the picture is the frame's border, which is black
            let [u, v, uw, vh] = s.view.uv;
            let [wu, wv, wuw, wvh] = GB_WINDOW;
            assert!(
                u >= -NEAR && v >= -NEAR && u + uw <= 1.0 + NEAR && v + vh <= 1.0 + NEAR,
                "{at}: the view shows more than the frame: {:?}",
                s.view.uv
            );
            assert!(
                u <= wu + NEAR
                    && v <= wv + NEAR
                    && u + uw >= wu + wuw - NEAR
                    && v + vh >= wv + wvh - NEAR,
                "{at}: the view shows less than the picture: {:?}",
                s.view.uv
            );

            // the view's scale is the picture's: the whole pixels the picture's edges are
            // rounded to hide no more than a part of one
            let [_, _, rw, rh] = s.view.rect;
            let (sx, sy) = (rw / (uw * 240.0), rh / (vh * 160.0));
            assert!(
                (sx - pw / 160.0).abs() < 1e-3 && (sy - ph / 144.0).abs() < 1e-3,
                "{at}: a game pixel is {sx} by {sy} panel pixels"
            );
        }
    }
}

#[test]
fn a_rim_runs_the_width_of_the_screen_where_the_picture_reaches_its_edge() {
    use omega_ui::{rim, RIM_W};
    use omega_zero::video_mode::rimmed_rect;

    // 720x720: the 10:9 picture is on the top and bottom edges of its screen
    let s = screen_on(Canvas::SQUARE, Platform::Gb, VideoMode::Aspect);
    let rimmed = rimmed_rect(picture_rect(Platform::Gb, s.view), s.view.rect);
    assert_eq!(rimmed, [0.0, 90.0, 720.0, 480.0]);
    assert_eq!(
        s.bands
            .iter()
            .map(|b| rim(*b, rimmed).1)
            .collect::<Vec<_>>(),
        vec![
            Some([0.0, 90.0 - RIM_W, 720.0, RIM_W]),
            Some([0.0, 570.0, 720.0, RIM_W])
        ],
        "a rim stops at the picture's corners, a step out of the black beside it"
    );

    // nothing else is rimmed another way than it was
    for c in Canvas::ALL {
        for platform in PLATFORMS.into_iter().chain(CONSOLES) {
            for mode in MODES {
                if keeps_its_shape(platform, mode) {
                    continue;
                }
                let s = screen_on(c, platform, mode);
                let picture = picture_rect(platform, s.view);
                assert_eq!(
                    rimmed_rect(picture, s.view.rect),
                    picture,
                    "{c:?} {platform:?} {mode:?}"
                );
            }
        }
    }
}

#[test]
fn each_size_up_is_no_smaller_and_a_screenshot_hides_all_of_the_game_behind_it() {
    for c in Canvas::ALL {
        for platform in PLATFORMS {
            let mut last = 0.0;
            for mode in MODES {
                let s = screen_on(c, platform, mode);
                let at = format!("{c:?} {platform:?} {mode:?}");
                let [_, _, w, h] = picture_rect(platform, s.view);
                assert!(
                    w * h >= last,
                    "{at}: the picture is smaller than the size below"
                );
                last = w * h;

                let [x, y, w, h] = s.view.rect;
                let [sx, sy, sw, sh] = s.still.rect;
                assert!(
                    sx <= x && sy <= y && sx + sw >= x + w && sy + sh >= y + h,
                    "{at}: the game shows round the screenshot drawn over it"
                );
            }
        }
    }
}

#[test]
fn a_gba_game_has_no_other_shape_to_be_kept_to() {
    for c in Canvas::ALL {
        assert_eq!(
            screen_on(c, Platform::Gba, VideoMode::Aspect),
            screen_on(c, Platform::Gba, VideoMode::Actual),
            "{c:?}"
        );
    }
}

#[test]
fn l1_and_r1_step_a_game_boy_picture_through_its_three_sizes_and_stop_at_the_ends() {
    assert_eq!(VideoMode::Actual.larger(), VideoMode::Aspect);
    assert_eq!(VideoMode::Aspect.larger(), VideoMode::Stretch);
    assert_eq!(VideoMode::Stretch.larger(), VideoMode::Stretch);
    assert_eq!(VideoMode::Stretch.smaller(), VideoMode::Aspect);
    assert_eq!(VideoMode::Aspect.smaller(), VideoMode::Actual);
    assert_eq!(VideoMode::Actual.smaller(), VideoMode::Actual);
}

#[test]
fn the_picture_and_its_bands_cover_every_canvas_exactly_once() {
    for c in Canvas::ALL {
        for platform in PLATFORMS {
            for mode in MODES {
                let s = screen_on(c, platform, mode);
                let covered =
                    area(s.view.rect, c) + s.bands.iter().map(|b| area(*b, c)).sum::<f32>();
                assert!(
                    (covered - (c.w * c.h) as f32).abs() < 0.5,
                    "{c:?} {platform:?} {mode:?}: {covered} of {} px covered",
                    c.w * c.h
                );
            }
        }
    }
}

#[test]
fn the_picture_is_the_game_s_own_window_inside_its_view() {
    use omega_zero::video_mode::picture_rect;
    let at = |c, p, m| picture_rect(p, screen_on(c, p, m).view);
    assert_eq!(
        at(Canvas::FOUR_THREE, Platform::Gba, VideoMode::Actual),
        [0.0, 0.0, 640.0, 427.0]
    );
    assert_eq!(
        at(Canvas::FOUR_THREE, Platform::Gb, VideoMode::Actual),
        [80.0, 24.0, 480.0, 432.0]
    );
    assert_eq!(
        at(Canvas::FOUR_THREE, Platform::Gbc, VideoMode::Stretch),
        [0.0, 0.0, 640.0, 480.0]
    );
    assert_eq!(
        at(Canvas::FOUR_THREE, Platform::Gbc, VideoMode::Aspect),
        [54.0, 0.0, 533.0, 480.0]
    );
    assert_eq!(
        at(Canvas::WIDE, Platform::Gb, VideoMode::Actual),
        [120.0, 24.0, 480.0, 432.0]
    );
    assert_eq!(
        at(Canvas::WIDE, Platform::Gba, VideoMode::Actual),
        [0.0, 0.0, 720.0, 480.0]
    );
}

use omega_zero::video_mode::{picture_rect, screen_on_frame};

const CONSOLES: [Platform; 5] = [
    Platform::Snes,
    Platform::Ps1,
    Platform::Pce,
    Platform::Nes,
    Platform::Md,
];

/// Every picture size the SNES and the PlayStation draw.
const FRAMES: [(u32, u32); 10] = [
    (256, 224),
    (256, 239),
    (512, 224),
    (512, 448),
    (256, 240),
    (320, 240),
    (368, 240),
    (512, 240),
    (640, 480),
    (320, 256),
];

#[test]
fn a_snes_game_is_twice_its_size_in_the_middle_of_every_canvas() {
    for (c, x, y) in [
        (Canvas::FOUR_THREE, 64.0, 16.0),
        (Canvas::WIDE, 104.0, 16.0),
        (Canvas::SQUARE, 104.0, 136.0),
    ] {
        let s = screen_on_frame(c, Platform::Snes, VideoMode::Actual, (256, 224));
        assert_eq!(s.view.rect, [x, y, 512.0, 448.0], "{c:?}");
        assert_eq!(s.view.uv, WHOLE_TEXTURE);
        assert_eq!(s.view.filter, Filter::Sharp);
        assert_eq!(s.still, s.view);
        assert_eq!(
            s.bands.len(),
            4,
            "{c:?}: the picture does not stand clear of every edge of the canvas"
        );
    }
}

#[test]
fn a_television_s_console_has_black_round_its_picture_and_a_handheld_its_console_s_body() {
    use omega_ui::BEZEL_FILL;
    use omega_zero::video_mode::surround;

    const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
    assert_ne!(
        BEZEL_FILL, BLACK,
        "the body would not show against the black"
    );
    assert_eq!(
        PLATFORMS.len() + CONSOLES.len(),
        Platform::ALL.len(),
        "a system is neither a handheld nor a television's console here"
    );
    for platform in PLATFORMS {
        assert_eq!(surround(platform), BEZEL_FILL, "{platform:?}");
    }
    for platform in CONSOLES {
        assert_eq!(surround(platform), BLACK, "{platform:?}");
    }

    // the bars this is for: a Mega Drive game at its actual size or at 4:3 on 720x480
    for (mode, rect, beside) in [
        (VideoMode::Actual, [40.0, 16.0, 640.0, 448.0], 4),
        (VideoMode::Aspect, [40.0, 0.0, 640.0, 480.0], 2),
    ] {
        let s = screen_on_frame(Canvas::WIDE, Platform::Md, mode, (320, 224));
        assert_eq!(s.view.rect, rect, "{mode:?}");
        assert_eq!(s.bands.len(), beside, "{mode:?}");
    }
}

#[test]
fn a_hi_res_or_interlaced_snes_frame_fills_the_same_rect() {
    for c in Canvas::ALL {
        let low = screen_on_frame(c, Platform::Snes, VideoMode::Actual, (256, 224)).view;
        for frame in [(512, 224), (512, 448), (256, 448)] {
            let s = screen_on_frame(c, Platform::Snes, VideoMode::Actual, frame);
            assert_eq!(s.view, low, "{c:?} {frame:?}");
        }
    }
}

#[test]
fn a_snes_game_showing_its_overscan_is_still_twice_its_size() {
    let s = screen_on_frame(
        Canvas::FOUR_THREE,
        Platform::Snes,
        VideoMode::Actual,
        (256, 239),
    );
    assert_eq!(s.view.rect, [64.0, 1.0, 512.0, 478.0]);
}

#[test]
fn a_console_kept_to_its_aspect_takes_a_television_s_shape() {
    for platform in [Platform::Snes, Platform::Pce, Platform::Ps1] {
        for (c, rect) in [
            (Canvas::FOUR_THREE, [0.0, 0.0, 640.0, 480.0]),
            (Canvas::WIDE, [40.0, 0.0, 640.0, 480.0]),
            (Canvas::SQUARE, [0.0, 90.0, 720.0, 540.0]),
        ] {
            let s = screen_on_frame(c, platform, VideoMode::Aspect, (256, 224));
            assert_eq!(s.view.rect, rect, "{platform:?} {c:?}");
            assert_eq!(s.view.filter, Filter::Sharp);
        }
    }
}

#[test]
fn a_stretched_console_fills_the_canvas() {
    for platform in [Platform::Snes, Platform::Pce, Platform::Ps1] {
        for c in Canvas::ALL {
            let s = screen_on_frame(c, platform, VideoMode::Stretch, (256, 224));
            assert_eq!(
                s.view.rect,
                [0.0, 0.0, c.w as f32, c.h as f32],
                "{platform:?} {c:?}"
            );
            assert!(s.bands.is_empty());
        }
    }
}

#[test]
fn a_pc_engine_game_is_twice_its_size_as_a_snes_game_is() {
    for c in Canvas::ALL {
        for frame in [(256, 240), (320, 240), (352, 240), (512, 240)] {
            let s = screen_on_frame(c, Platform::Pce, VideoMode::Actual, frame);
            assert_eq!(
                (s.view.rect[2], s.view.rect[3]),
                (512.0, 480.0),
                "{c:?} {frame:?}"
            );
        }
    }
}

#[test]
fn a_playstation_game_at_its_actual_size_is_a_whole_scale_of_its_lines() {
    let at = |c, frame| {
        screen_on_frame(c, Platform::Ps1, VideoMode::Actual, frame)
            .view
            .rect
    };
    assert_eq!(at(Canvas::FOUR_THREE, (320, 240)), [0.0, 0.0, 640.0, 480.0]);
    assert_eq!(at(Canvas::WIDE, (320, 240)), [40.0, 0.0, 640.0, 480.0]);
    assert_eq!(
        at(Canvas::FOUR_THREE, (320, 224)),
        [22.0, 16.0, 597.0, 448.0]
    );
    assert_eq!(
        at(Canvas::FOUR_THREE, (640, 480)),
        at(Canvas::FOUR_THREE, (320, 240)),
        "an interlaced frame is not the size of its field"
    );
}

#[test]
fn select_y_goes_round_integer_aspect_and_stretch() {
    assert_eq!(VideoMode::Actual.next(), VideoMode::Aspect);
    assert_eq!(VideoMode::Aspect.next(), VideoMode::Stretch);
    assert_eq!(VideoMode::Stretch.next(), VideoMode::Actual);
    assert_eq!(VideoMode::default_for(Platform::Ps1), VideoMode::Aspect);
    for p in [Platform::Snes, Platform::Pce, Platform::Gba, Platform::Gb] {
        assert_eq!(VideoMode::default_for(p), VideoMode::Actual, "{p:?}");
    }
    for m in [VideoMode::Actual, VideoMode::Aspect, VideoMode::Stretch] {
        assert_eq!(VideoMode::parse(m.as_str()), Some(m));
    }
}

#[test]
fn a_playstation_game_is_4_3_and_any_frame_size_fills_it() {
    for (c, rect) in [
        (Canvas::FOUR_THREE, [0.0, 0.0, 640.0, 480.0]),
        (Canvas::WIDE, [40.0, 0.0, 640.0, 480.0]),
        (Canvas::SQUARE, [0.0, 90.0, 720.0, 540.0]),
    ] {
        for frame in FRAMES {
            let s = screen_on_frame(c, Platform::Ps1, VideoMode::Aspect, frame);
            assert_eq!(s.view.rect, rect, "{c:?} {frame:?}");
            assert_eq!(s.view.uv, WHOLE_TEXTURE);
            assert_eq!(s.view.filter, Filter::Sharp);
        }
    }
    assert!(
        screen_on_frame(
            Canvas::FOUR_THREE,
            Platform::Ps1,
            VideoMode::Aspect,
            (320, 240)
        )
        .bands
        .is_empty(),
        "320x240 at 2x fills 640x480"
    );
    assert_eq!(
        screen_on_frame(Canvas::WIDE, Platform::Ps1, VideoMode::Aspect, (320, 240)).bands,
        vec![[0.0, 0.0, 40.0, 480.0], [680.0, 0.0, 40.0, 480.0]]
    );
}

#[test]
fn a_stretched_playstation_game_fills_the_canvas() {
    for c in Canvas::ALL {
        let s = screen_on_frame(c, Platform::Ps1, VideoMode::Stretch, (320, 240));
        assert_eq!(s.view.rect, [0.0, 0.0, c.w as f32, c.h as f32]);
        assert!(s.bands.is_empty());
    }
}

#[test]
fn a_console_s_picture_and_its_bands_cover_every_canvas_exactly_once() {
    for c in Canvas::ALL {
        for platform in CONSOLES {
            for mode in MODES {
                for frame in FRAMES {
                    let s = screen_on_frame(c, platform, mode, frame);
                    let covered =
                        area(s.view.rect, c) + s.bands.iter().map(|b| area(*b, c)).sum::<f32>();
                    assert!(
                        (covered - (c.w * c.h) as f32).abs() < 0.5,
                        "{c:?} {platform:?} {mode:?} {frame:?}: {covered} px covered"
                    );
                    let [x, y, w, h] = s.view.rect;
                    assert!(
                        x >= 0.0 && y >= 0.0 && x + w <= c.w as f32 && y + h <= c.h as f32,
                        "{c:?} {platform:?} {mode:?} {frame:?}: the picture leaves the canvas"
                    );
                    assert_eq!(
                        picture_rect(platform, s.view),
                        s.view.rect,
                        "the whole frame is the game's picture"
                    );
                }
            }
        }
    }
}

#[test]
fn a_handheld_s_screen_ignores_the_frame_size() {
    for c in Canvas::ALL {
        for platform in PLATFORMS {
            for mode in MODES {
                assert_eq!(
                    screen_on_frame(c, platform, mode, (640, 480)),
                    screen_on(c, platform, mode),
                    "{c:?} {platform:?} {mode:?}"
                );
            }
        }
    }
}

#[test]
fn before_its_first_frame_a_console_game_is_laid_out_for_its_usual_picture() {
    for c in Canvas::ALL {
        for platform in CONSOLES {
            assert_eq!(
                screen_on(c, platform, VideoMode::Actual),
                screen_on_frame(c, platform, VideoMode::Actual, platform.picture())
            );
        }
    }
}

#[test]
fn a_sharp_screen_filter_takes_every_picture_and_its_still_off_the_mask_and_changes_nothing_else() {
    use omega_store::ScreenFilter;
    use omega_zero::video_mode::filtered;
    for c in Canvas::ALL {
        for platform in Platform::ALL {
            for mode in MODES {
                let s = screen_on(c, platform, mode);
                let at = format!("{}x{} {platform:?} {mode:?}", c.w, c.h);
                assert_eq!(
                    filtered(s.clone(), ScreenFilter::Lcd),
                    s,
                    "LCD changed {at}"
                );
                let sharp = filtered(s.clone(), ScreenFilter::Sharp);
                assert_eq!(sharp.view.filter, Filter::Sharp, "{at}");
                assert_eq!(sharp.still.filter, Filter::Sharp, "{at} still");
                assert_eq!(
                    (
                        sharp.view.rect,
                        sharp.view.uv,
                        sharp.still.rect,
                        sharp.still.uv
                    ),
                    (s.view.rect, s.view.uv, s.still.rect, s.still.uv),
                    "SHARP moved {at}"
                );
                assert_eq!(sharp.bands, s.bands, "SHARP moved the bands on {at}");
            }
        }
    }
}

#[test]
fn a_mega_drive_game_is_twice_its_320_pixel_lines_in_either_mode() {
    for (c, x) in [
        (Canvas::FOUR_THREE, 0.0),
        (Canvas::WIDE, 40.0),
        (Canvas::SQUARE, 40.0),
    ] {
        for frame in [(320, 224), (256, 224)] {
            let s = screen_on_frame(c, Platform::Md, VideoMode::Actual, frame);
            assert_eq!(
                (s.view.rect[0], s.view.rect[2], s.view.rect[3]),
                (x, 640.0, 448.0),
                "{c:?} {frame:?}"
            );
        }
    }
    assert_eq!(
        screen_on_frame(
            Canvas::FOUR_THREE,
            Platform::Md,
            VideoMode::Actual,
            (320, 240)
        )
        .view
        .rect,
        [0.0, 0.0, 640.0, 480.0],
        "a PAL game's 240 lines are not twice"
    );
}
