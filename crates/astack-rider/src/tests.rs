use assert_no_alloc::{AllocDisabler, assert_no_alloc, violation_count};

use super::*;

#[global_allocator]
static ALLOCATOR: AllocDisabler = AllocDisabler;

const SETTINGS: RiderSettings = RiderSettings {
    speech: Range {
        from_lufs: -20.0,
        to_lufs: -18.0,
    },
    music: Range {
        from_lufs: -15.0,
        to_lufs: -12.5,
    },
    most_db: 12.0,
    mood: 0.0,
};
const TALK: Option<Kind> = Some(Kind::Speech);
const SONG: Option<Kind> = Some(Kind::Music);

fn rider() -> Rider {
    Rider::new(&SETTINGS).unwrap()
}

/// So many seconds of one sound; the gain after them.
fn after(it: &mut Rider, seconds: u32, kind: Option<Kind>, loudness: f64) -> f64 {
    for _ in 0..seconds {
        it.second(kind, loudness);
    }
    it.gain_db()
}

#[track_caller]
fn is(gain: f64, wanted: f64) {
    assert!((gain - wanted).abs() < 1e-6, "{gain} dB, not {wanted}");
}

#[test]
fn a_new_speaker_is_brought_to_the_near_end_of_the_range() {
    let mut it = rider();
    // Two seconds are left out, three more make the first words.
    is(after(&mut it, 5, TALK, -26.0), 0.0);
    is(after(&mut it, 1, TALK, -26.0), 1.0);
    is(after(&mut it, 5, TALK, -26.0), 6.0);
    is(after(&mut it, 600, TALK, -26.0), 6.0);
    is(after(&mut rider(), 60, TALK, -10.0), -8.0);
}

#[test]
fn a_speaker_is_new_for_fifteen_seconds() {
    let mut it = Rider::new(&RiderSettings {
        most_db: 20.0,
        ..SETTINGS
    })
    .unwrap();
    // Twelve fast steps from the fourth second on, then slow ones.
    is(after(&mut it, 2 + 15, TALK, -40.0), 12.0);
    is(after(&mut it, 1, TALK, -40.0), 12.2);
    is(after(&mut it, 100, TALK, -40.0), 20.0);
}

#[test]
fn within_the_range_nothing_moves() {
    for loudness in [-20.0, -19.0, -18.0] {
        is(after(&mut rider(), 100, TALK, loudness), 0.0);
    }
    for loudness in [-15.0, -13.0, -12.5] {
        is(after(&mut rider(), 100, SONG, loudness), 0.0);
    }
}

#[test]
fn a_speaker_who_changes_is_followed_slowly() {
    let mut it = rider();
    after(&mut it, 60, TALK, -19.0);
    // Until the mean of 30 seconds is far off.
    after(&mut it, 25, TALK, -30.0);
    let before = it.gain_db();
    is(after(&mut it, 5, TALK, -30.0), before + 1.0);
    // Down as well, where it is not too loud at once.
    let mut it = rider();
    after(&mut it, 60, TALK, -19.0);
    let speech = Range {
        from_lufs: -23.0,
        to_lufs: -21.0,
    };
    it.set(&RiderSettings { speech, ..SETTINGS }).unwrap();
    is(after(&mut it, 5, TALK, -19.0), -1.5);
}

#[test]
fn a_louder_speaker_does_not_wait_for_a_pause() {
    for mood in [0.0, 0.5, 1.0] {
        let mut it = with_mood(mood);
        is(after(&mut it, 302, TALK, -29.0), 9.0);
        // At once down to 4 LU over the range, then known as another one.
        let gain = after(&mut it, 4, TALK, -19.0);
        assert!((5.0..6.4).contains(&gain), "{gain}");
        after(&mut it, 18, TALK, -19.0);
        is(after(&mut it, 1, TALK, -19.0), 1.0);
        is(after(&mut it, 60, TALK, -19.0), 1.0);
    }
}

#[test]
fn too_loud_at_once_goes_fast_to_four_over_the_range() {
    let mut it = with_mood(1.0);
    is(after(&mut it, 302, TALK, -25.0), 5.0);
    is(after(&mut it, 1, TALK, -19.0), 5.0);
    // The mean of three seconds is 4.3 LU over the range with these 5 dB.
    is(after(&mut it, 1, TALK, -18.0), 5.0);
    let three = [-19.0, -18.0, -17.0].map(|loud: f64| 10_f64.powf(loud / 10.0));
    let mean = 10.0 * (three.iter().sum::<f64>() / 3.0).log10();
    is(
        after(&mut it, 1, TALK, -17.0),
        5.0_f64.min(-14.0 - mean).max(4.0),
    );
}

#[test]
fn who_is_another_speaker() {
    // How loud before, for how many seconds, and how loud then, for how many.
    for (before, long, loud, seconds, is_another) in [
        (-25.0, 300, -18.0, 60, true),
        // Not loud enough for it, or not for long enough, or not too loud.
        (-25.0, 300, -19.1, 60, false),
        (-25.0, 300, -18.0, 5, false),
        (-39.0, 300, -31.0, 60, false),
        // Who has only begun is brought in fast anyway.
        (-25.0, 6, -18.0, 9, false),
    ] {
        let mut it = with_mood(1.0);
        after(&mut it, 2 + long, TALK, before);
        after(&mut it, seconds, TALK, loud);
        assert_eq!(it.lasts < long + seconds, is_another, "{before} {loud}");
    }
}

#[test]
fn the_edges_of_who_is_louder() {
    // For how long, how loud the last minutes were, and the gain. It is 0 LUFS
    // now, and the range ends at -18.
    for (lasts, minutes, gain, is_louder) in [
        (16, -6.1, -17.9, true),
        (15, -6.1, -17.9, false),
        (16, -6.0, -17.9, false),
        (16, -6.1, -18.0, false),
    ] {
        let mut it = Rider::at(&SETTINGS, gain).unwrap();
        it.lasts = lasts;
        it.minutes.push(minutes);
        (0..NOW).for_each(|_| it.speech.push(0.0));
        assert_eq!(
            it.louder(),
            is_louder.then_some(0.0),
            "{lasts} {minutes} {gain}"
        );
    }
}

#[test]
fn the_edges_of_who_is_back() {
    // For how long, how loud it is now, and in two seconds of the twelve; the
    // one before was at -30, the louder one at -20.
    for (lasts, now, two, is_back) in [
        (12, -30.0, -30.0, true),
        (299, -32.9, -32.9, true),
        (12, -27.6, -25.2, true),
        (11, -30.0, -30.0, false),
        (300, -30.0, -30.0, false),
        (12, -33.0, -33.0, false),
        (12, -27.0, -27.0, false),
        (12, -30.0, -25.0, false),
    ] {
        let mut it = rider();
        it.lasts = lasts;
        let mut minutes = Lasting::new();
        minutes.push(-30.0);
        let louder = -20.0;
        it.before = Some(Before { minutes, louder });
        (0..10).for_each(|_| it.speech.push(now));
        (0..2).for_each(|_| it.speech.push(two));
        assert_eq!(it.back().is_some(), is_back, "{lasts} {now} {two}");
    }
}

#[test]
fn who_was_interrupted_is_brought_back() {
    for (loudness, seconds) in [(-19.0, 7), (-22.0, 10), (-19.0, 200)] {
        let mut it = with_mood(0.5);
        is(after(&mut it, 302, TALK, -29.0), 9.0);
        after(&mut it, seconds, TALK, loudness);
        let gain = after(&mut it, 55, TALK, -29.0);
        assert!(gain > 8.5, "{loudness} {seconds}: {gain}");
    }
}

#[test]
fn a_quiet_aside_of_the_louder_one_is_not_the_other_one() {
    let mut it = with_mood(0.5);
    after(&mut it, 302, TALK, -29.0);
    is(after(&mut it, 60, TALK, -19.0), 1.0);
    let gain = after(&mut it, 10, TALK, -28.0);
    assert!(gain < 2.0, "{gain}");
    assert!(after(&mut it, 30, TALK, -19.0) < 2.0);
}

#[test]
fn a_slow_prayer_is_judged_by_its_words() {
    let mut it = rider();
    for _ in 0..60 {
        after(&mut it, 2, TALK, -25.0);
        let gain = after(&mut it, 3, TALK, -45.0);
        assert!(gain < 5.001, "{gain}");
    }
    is(it.gain_db(), 5.0);
}

#[test]
fn a_word_and_a_long_pause_do_not_lift_the_room() {
    for (words, gaps) in [(1, 5), (1, 8), (3, 20)] {
        for mood in [0.0, 1.0] {
            let mut it = with_mood(mood);
            after(&mut it, 2, TALK, -25.0);
            for _ in 0..12 {
                after(&mut it, words, TALK, -25.0);
                let gain = after(&mut it, gaps, TALK, -45.0);
                assert!(gain < 5.001, "{words} {gaps} {mood}: {gain}");
            }
        }
    }
}

#[test]
fn a_slow_prayer_goes_on_after_an_interruption() {
    let mut it = with_mood(0.5);
    let pray = |it: &mut Rider, times: u32| {
        for _ in 0..times {
            after(it, 2, TALK, -29.0);
            after(it, 4, TALK, -45.0);
        }
        it.gain_db()
    };
    after(&mut it, 6, TALK, -29.0);
    let before = pray(&mut it, 50);
    assert!((8.9..9.1).contains(&before), "{before}");
    assert!(after(&mut it, 40, TALK, -19.0) < 1.5);
    let gain = pray(&mut it, 10);
    assert!(gain > 8.5, "{gain}");
}

#[test]
fn a_smaller_most_is_gone_to_at_the_usual_pace() {
    let mut it = rider();
    is(after(&mut it, 60, TALK, -26.0), 6.0);
    let most_db = 3.0;
    it.set(&RiderSettings {
        most_db,
        ..SETTINGS
    })
    .unwrap();
    is(after(&mut it, 5, TALK, -26.0), 4.5);
    is(after(&mut it, 20, TALK, -26.0), 3.0);
}

#[test]
fn who_gets_louder_and_louder_is_not_led_slower() {
    let mut it = Rider::at(&SETTINGS, 4.0).unwrap();
    after(&mut it, 60, TALK, -22.0);
    let mut loudness = -18.0;
    let before = it.gain_db();
    for _ in 0..20 {
        loudness += 0.1;
        it.second(TALK, loudness);
    }
    let gain = it.gain_db();
    assert!(gain < before - 3.0, "{before} {gain}");
}

#[test]
fn a_shout_or_a_cough_is_nobody_else() {
    for mood in [0.0, 1.0] {
        let mut it = with_mood(mood);
        is(after(&mut it, 302, TALK, -30.0), 10.0);
        // The loudness of three seconds holds it for three.
        after(&mut it, 3, TALK, -10.0);
        for _ in 0..60 {
            let gain = after(&mut it, 1, TALK, -30.0);
            assert!(gain > 3.0, "{mood}: {gain}");
        }
        assert_eq!(it.lasts, 363);
    }
}

#[test]
fn who_is_new_may_begin_softly() {
    // Within fifteen seconds a loud one is believed, later it is a shout, and
    // only what is too loud at once is taken away.
    for (seconds, wanted) in [(14, 9.0), (15, 10.0 - 2.0 / 3.0)] {
        let mut it = rider();
        is(after(&mut it, 2 + seconds, TALK, -30.0), 10.0);
        is(after(&mut it, 1, TALK, -10.0), wanted);
    }
}

#[test]
fn a_louder_one_with_few_words_is_led_down_too() {
    for mood in [0.0, 0.5] {
        let mut it = with_mood(mood);
        is(after(&mut it, 302, TALK, -29.0), 9.0);
        for _ in 0..8 {
            after(&mut it, 3, TALK, -14.0);
            after(&mut it, 5, TALK, -45.0);
        }
        let gain = it.gain_db();
        // At most 3 LU over the range, and the last steps of the way.
        assert!(gain < 0.0, "{mood}: {gain}");
    }
}

#[test]
fn soft_keys_in_a_pause_of_the_louder_one_are_not_lifted_fast() {
    let mut it = with_mood(0.5);
    after(&mut it, 302, TALK, -29.0);
    is(after(&mut it, 60, TALK, -19.0), 1.0);
    let gain = after(&mut it, 20, TALK, -30.0);
    assert!(gain < 3.1, "{gain}");
    // One loud second is not the louder one again.
    after(&mut it, 1, TALK, -19.0);
    assert!(it.lasts > FRESH);
    assert!(after(&mut it, 20, TALK, -19.0) < 1.1);
}

#[test]
fn two_in_a_conversation_are_known_again() {
    for mood in [0.0, 0.5, 1.0] {
        let mut it = with_mood(mood);
        after(&mut it, 302, TALK, -29.0);
        for _ in 0..3 {
            for (loudness, wanted) in [(-19.0, 1.0), (-29.0, 9.0)] {
                let gain = after(&mut it, 60, TALK, loudness);
                assert!((gain - wanted).abs() < 0.2, "{gain}, not {wanted}");
            }
        }
    }
}

#[test]
fn it_goes_on_from_a_gain() {
    for gain in [-20.0, -7.3, 0.0, 9.7, 20.0] {
        let mut settings = SETTINGS;
        settings.most_db = 20.0;
        let mut it = Rider::at(&settings, gain).unwrap();
        is(it.gain_db(), gain);
        is(after(&mut it, 10, None, -70.0), gain);
        is(after(&mut it, 60, TALK, -19.0 - gain), gain);
    }
    // Beyond the most it is led back.
    let mut it = Rider::at(&SETTINGS, 15.0).unwrap();
    is(after(&mut it, 2 + 30, TALK, -40.0), 12.0);
    assert!(Rider::at(&SETTINGS, 20.1).is_err());
    assert!(Rider::at(&SETTINGS, f64::NAN).is_err());
    let mut settings = SETTINGS;
    settings.most_db = -1.0;
    assert!(Rider::at(&settings, 0.0).is_err());
}

fn with_mood(mood: f64) -> Rider {
    Rider::new(&RiderSettings { mood, ..SETTINGS }).unwrap()
}

#[test]
fn the_mood_of_speech_stays_as_far_as_it_is_set() {
    // Five minutes at -19, then one at -25: all of it is led back, half, or as
    // far as the middle of five minutes left the range.
    let out = [0.0, 0.5, 1.0].map(|mood| {
        let mut it = with_mood(mood);
        after(&mut it, 302, TALK, -19.0);
        after(&mut it, 60, TALK, -25.0)
    });
    is(out[0], 5.0);
    assert!((1.9..2.5).contains(&out[1]), "{}", out[1]);
    is(out[2], 0.0);
}

#[test]
fn what_lasts_is_led_back_with_the_mood_too() {
    let mut it = with_mood(1.0);
    after(&mut it, 302, TALK, -19.0);
    is(after(&mut it, 330, TALK, -25.0), 5.0);
}

#[test]
fn a_loud_passage_does_not_push_a_soft_speaker_down() {
    let mut it = with_mood(1.0);
    is(after(&mut it, 302, TALK, -30.0), 10.0);
    after(&mut it, 40, TALK, -10.0);
    // Two minutes later he is heard, and stays so while the loud one is among
    // the last five minutes.
    after(&mut it, 120, TALK, -30.0);
    for _ in 0..240 {
        let gain = after(&mut it, 1, TALK, -30.0);
        assert!(gain > 5.0, "{gain}");
    }
}

#[test]
fn a_loud_mood_ends_three_over_the_range() {
    let mut it = with_mood(1.0);
    after(&mut it, 302, TALK, -19.0);
    is(after(&mut it, 60, TALK, -13.0), -2.0);
}

#[test]
fn a_new_speaker_is_brought_in_as_fast_with_the_mood() {
    is(after(&mut with_mood(1.0), 11, TALK, -26.0), 6.0);
}

#[test]
fn settings_without_the_mood_are_as_before() {
    let old = r#"{"speech":{"from_lufs":-20,"to_lufs":-18},
        "music":{"from_lufs":-15,"to_lufs":-12.5},"most_db":12}"#;
    let read: RiderSettings = serde_json::from_str(old).unwrap();
    assert_eq!(read, SETTINGS);
}

#[test]
fn speech_is_judged_without_the_gaps() {
    let mut it = rider();
    for _ in 0..30 {
        after(&mut it, 2, TALK, -25.0);
        after(&mut it, 1, TALK, -45.0);
    }
    is(it.gain_db(), 5.0);
}

#[test]
fn after_a_pause_it_may_be_another_speaker() {
    for (before, loudness) in [(-29.0, -15.0), (-12.0, -28.0)] {
        for kind in [None, SONG] {
            let mut it = rider();
            after(&mut it, 60, TALK, before);
            after(&mut it, 60, kind, -70.0);
            after(&mut it, 30, TALK, loudness);
            let out = it.gain_db() + loudness;
            assert!((-20.1..-17.9).contains(&out), "{out}");
        }
    }
}

#[test]
fn a_pause_and_what_is_neither_change_nothing() {
    let mut it = rider();
    is(after(&mut it, 60, TALK, -26.0), 6.0);
    is(after(&mut it, 60, TALK, -50.0), 6.0);
    is(after(&mut it, 60, TALK, -26.0), 6.0);
    is(after(&mut it, 60, None, -60.0), 6.0);
    is(after(&mut it, 60, None, -8.0), 6.0);
    // From just over the pause it counts.
    is(after(&mut it, 60, TALK, -49.9), 12.0);
}

#[test]
fn the_first_song_is_led_slowly_up() {
    let mut it = rider();
    is(after(&mut it, 2 + 10, SONG, -20.0), 0.5);
    is(after(&mut it, 10, SONG, -20.0), 1.0);
    is(after(&mut it, 200, SONG, -20.0), 5.0);
}

#[test]
fn a_loud_song_goes_slowly_down_and_what_is_far_too_loud_fast() {
    let mut it = rider();
    is(after(&mut it, 2 + 10, SONG, -10.0), -0.5);
    is(after(&mut it, 200, SONG, -10.0), -2.5);
    // 6.5 LU over the range: fast to 3 over it, then slowly.
    let mut it = rider();
    is(after(&mut it, 2 + 3, SONG, -6.0), -3.0);
    is(after(&mut it, 1, SONG, -6.0), -3.5);
    is(after(&mut it, 10, SONG, -6.0), -4.0);
    is(after(&mut it, 200, SONG, -6.0), -6.5);
    // Nothing is louder than 0.
    is(after(&mut rider(), 100, SONG, 10.0), -12.0);
}

#[test]
fn a_quiet_verse_falls_and_a_climax_stays() {
    let mut it = rider();
    is(after(&mut it, 150, SONG, -16.0), 1.0);
    // A verse 10 LU softer: the full passages are still those of the chorus.
    is(after(&mut it, 60, SONG, -26.0), 1.0);
    // Half a minute that is 4 LU louder.
    after(&mut it, 100, SONG, -16.0);
    is(after(&mut it, 25, SONG, -12.0), 1.0);
}

#[test]
fn nothing_is_added_while_it_is_quiet() {
    let mut it = rider();
    after(&mut it, 60, SONG, -20.0);
    // 3 LU under the full passages is not quiet, 5 LU is.
    let before = it.gain_db();
    is(after(&mut it, 10, SONG, -23.0), before + 0.5);
    after(&mut it, 8, SONG, -25.0);
    let before = it.gain_db();
    is(after(&mut it, 5, SONG, -25.0), before);
    // Until the full passages are forgotten.
    let mut it = rider();
    after(&mut it, 20, SONG, -14.0);
    is(after(&mut it, 50, SONG, -19.0), 0.0);
    assert!(after(&mut it, 100, SONG, -19.0) > 2.0);
}

#[test]
fn nothing_is_added_while_it_is_loud_enough() {
    let mut it = rider();
    is(after(&mut it, 2 + 60, SONG, -20.0), 3.0);
    // With the gain it is in the range now, though the song was under it.
    after(&mut it, 6, SONG, -16.0);
    let before = it.gain_db();
    is(after(&mut it, 5, SONG, -16.0), before);
}

#[test]
fn a_quiet_verse_of_a_song_that_is_too_loud_is_still_led_down() {
    let mut it = rider();
    after(&mut it, 20, SONG, -8.0);
    after(&mut it, 8, SONG, -14.0);
    let before = it.gain_db();
    is(after(&mut it, 5, SONG, -14.0), before - 0.25);
}

#[test]
fn music_comes_back_to_its_gain() {
    let mut it = rider();
    is(after(&mut it, 300, SONG, -18.0), 3.0);
    is(after(&mut it, 100, TALK, -28.0), 8.0);
    // It begins softly: 1 dB a second to 3 dB, and nothing is added.
    is(after(&mut it, 2 + 1, SONG, -26.0), 7.0);
    is(after(&mut it, 4, SONG, -26.0), 3.0);
    is(after(&mut it, 60, SONG, -26.0), 3.0);
}

#[test]
fn a_loud_song_after_a_soft_one_does_not_begin_too_loud() {
    let mut it = rider();
    is(after(&mut it, 500, SONG, -26.0), 11.0);
    is(after(&mut it, 100, TALK, -19.0), 1.0);
    after(&mut it, 3, SONG, -13.0);
    for _ in 0..120 {
        let out = it.second(SONG, -13.0) - 13.0;
        assert!(out < -12.4, "{out}");
    }
}

#[test]
fn a_song_that_breaks_out_of_a_soft_beginning_is_caught() {
    let mut it = rider();
    is(after(&mut it, 100, TALK, -29.0), 9.0);
    is(after(&mut it, 2 + 28, SONG, -26.0), 9.0 + 28.0 * 0.05);
    after(&mut it, 20, SONG, -12.0);
    let out = it.gain_db() - 12.0;
    assert!(out < -9.4, "{out}");
}

#[test]
fn a_long_way_back_and_a_short_song_do_not_spoil_the_gain_of_music() {
    let mut it = rider();
    is(after(&mut it, 500, SONG, -2.0), -10.5);
    is(after(&mut it, 100, TALK, -32.0), 12.0);
    // Ten seconds of music on the way, then speech again.
    is(after(&mut it, 2 + 10, SONG, -2.0), 2.0);
    is(after(&mut it, 100, TALK, -32.0), 12.0);
    is(after(&mut it, 2 + 23, SONG, -2.0), -10.5);
}

#[test]
fn new_settings_are_gone_to_and_wrong_ones_refused() {
    let mut it = rider();
    is(after(&mut it, 60, TALK, -26.0), 6.0);
    let mut settings = SETTINGS;
    settings.most_db = 3.0;
    it.set(&settings).unwrap();
    is(after(&mut it, 60, None, -26.0), 6.0);
    is(after(&mut it, 60, TALK, -26.0), 3.0);
    let wrong: [fn(&mut RiderSettings); 8] = [
        |s| s.speech.from_lufs = -41.0,
        |s| s.speech.to_lufs = -20.1,
        |s| s.music.from_lufs = f64::NAN,
        |s| s.music.to_lufs = 0.1,
        |s| s.most_db = -0.1,
        |s| s.most_db = 20.1,
        |s| s.mood = -0.1,
        |s| s.mood = 1.1,
    ];
    for wrong in wrong {
        let mut settings = SETTINGS;
        wrong(&mut settings);
        assert!(it.set(&settings).is_err());
        assert!(Rider::new(&settings).is_err());
    }
    is(after(&mut it, 60, TALK, -26.0), 3.0);
}

#[test]
fn broken_numbers_do_no_harm() {
    let mut it = rider();
    is(after(&mut it, 60, TALK, -26.0), 6.0);
    is(after(&mut it, 60, TALK, f64::NAN), 6.0);
    is(after(&mut it, 60, SONG, f64::NEG_INFINITY), 6.0);
    is(after(&mut it, 60, TALK, f64::INFINITY), -12.0);
    is(after(&mut it, 200, TALK, -26.0), 6.0);
}

#[test]
fn nothing_is_allocated() {
    assert_no_alloc(|| {
        let mut it = rider();
        for kind in [TALK, SONG, None, SONG] {
            after(&mut it, 200, kind, -20.0);
        }
    });
    assert_eq!(violation_count(), 0);
}

/// Sounds one after the other as an application hands them over: the loudness
/// is that of the last three seconds, whatever sounded in them. The gain after
/// each sound.
fn one_after_the_other(sounds: &[(u32, Option<Kind>, f64)]) -> Vec<f64> {
    let mut it = rider();
    let mut last = [0.0; 3];
    let mut sound = |&(seconds, kind, loudness): &(u32, Option<Kind>, f64)| {
        for _ in 0..seconds {
            last.rotate_left(1);
            last[2] = 10_f64.powf(loudness / 10.0);
            it.second(kind, 10.0 * (last.iter().sum::<f64>() / 3.0).log10());
        }
        it.gain_db()
    };
    sounds.iter().map(&mut sound).collect()
}

#[test]
fn applause_or_a_song_before_the_words_does_not_count_as_words() {
    for before in [(10, None, -8.0), (60, SONG, -12.5)] {
        let gains = one_after_the_other(&[before, (15, TALK, -26.0)]);
        is(gains[1], 6.0);
    }
    let gains = one_after_the_other(&[
        (300, SONG, -18.0),
        (60, TALK, -19.0),
        (10, None, -8.0),
        (30, SONG, -18.0),
    ]);
    is(gains[0], 3.0);
    is(gains[3], 3.0);
}

#[test]
fn a_loud_beginning_does_not_spoil_the_gain_of_music() {
    let mut it = rider();
    is(after(&mut it, 300, SONG, -18.0), 3.0);
    after(&mut it, 60, TALK, -19.0);
    after(&mut it, 5, SONG, -10.0);
    is(after(&mut it, 20, SONG, -18.0), 3.0);
}

#[test]
fn a_second_without_word_changes_nothing() {
    // In a climax, and before a quiet phrase of the same speaker.
    for (kind, loudness, then) in [(SONG, -14.0, -9.7), (TALK, -25.0, -35.0)] {
        let gain = |gap: u32| {
            let mut it = rider();
            after(&mut it, 150, kind, loudness);
            after(&mut it, 5, kind, then);
            after(&mut it, gap, None, then);
            after(&mut it, 12, kind, then)
        };
        for gap in [1, 4] {
            assert!((gain(gap) - gain(0)).abs() < 0.5, "{}", gain(gap));
        }
    }
}

#[test]
fn a_loud_song_after_a_lifted_speaker_goes_down_fast() {
    let mut it = rider();
    is(after(&mut it, 300, SONG, -13.0), 0.0);
    is(after(&mut it, 100, TALK, -28.0), 8.0);
    is(after(&mut it, 2 + 1, SONG, -13.0), 7.0);
    is(after(&mut it, 7, SONG, -13.0), 0.0);
}

#[test]
fn a_speaker_does_not_go_to_the_gain_of_music() {
    let mut it = rider();
    is(after(&mut it, 300, SONG, -18.0), 3.0);
    is(after(&mut it, 100, TALK, -28.0), 8.0);
    after(&mut it, 10, None, -60.0);
    is(after(&mut it, 2, TALK, -28.0), 8.0);
}

#[test]
fn back_at_its_gain_a_climax_is_a_climax() {
    let mut it = rider();
    is(after(&mut it, 100, SONG, -14.0), 0.0);
    after(&mut it, 60, TALK, -19.0);
    is(after(&mut it, 10, SONG, -14.0), 0.0);
    is(after(&mut it, 10, SONG, -11.0), 0.0);
}

#[test]
fn a_way_back_that_is_not_allowed_ends_after_thirty_seconds() {
    let mut it = rider();
    is(after(&mut it, 500, SONG, -26.0), 11.0);
    after(&mut it, 60, TALK, -19.0);
    after(&mut it, 2 + 29, SONG, -13.0);
    is(it.music_had.unwrap(), 11.0);
    after(&mut it, 1, SONG, -13.0);
    is(it.music_had.unwrap(), 0.5);
}

#[test]
fn on_the_way_back_a_quiet_verse_is_not_lifted() {
    let mut it = rider();
    is(after(&mut it, 500, SONG, -26.0), 11.0);
    is(after(&mut it, 100, TALK, -19.0), 1.0);
    let before = after(&mut it, 10, SONG, -13.0);
    assert!(after(&mut it, 12, SONG, -22.0) < before + 0.6);
}

#[test]
fn a_second_of_the_other_kind_changes_nothing() {
    for (kind, other, loudness, then) in [(SONG, TALK, -14.0, -9.7), (TALK, SONG, -25.0, -35.0)] {
        let gain = |gap: u32| {
            let mut it = rider();
            after(&mut it, 150, kind, loudness);
            after(&mut it, 5, kind, then);
            after(&mut it, gap, other, then);
            after(&mut it, 12, kind, then)
        };
        for gap in [1, 2] {
            assert!((gain(gap) - gain(0)).abs() < 0.5, "{}", gain(gap));
        }
    }
}

#[test]
fn a_rest_of_the_music_does_not_count_as_the_speaker() {
    let mut it = rider();
    after(&mut it, 30, SONG, -14.0);
    after(&mut it, 2, TALK, -14.0);
    is(after(&mut it, 1, TALK, -14.9), 0.0);
    is(after(&mut it, 3, TALK, -35.0), 0.0);
    is(after(&mut it, 1, TALK, -35.0), 1.0);
    is(after(&mut it, 11, TALK, -35.0), 12.0);
    // Somebody too loud is led down from the second one on.
    let mut it = rider();
    after(&mut it, 30, SONG, -14.0);
    after(&mut it, 2, TALK, -8.0);
    is(after(&mut it, 1, TALK, -8.0), 0.0);
    is(after(&mut it, 1, TALK, -8.0), -1.0);
}

#[test]
fn after_a_pause_the_first_word_counts() {
    // At this loudness there is a pause, as if nothing had been told.
    for before in [None, Some(-50.0)] {
        let mut it = rider();
        if let Some(loudness) = before {
            after(&mut it, 9, None, loudness);
        }
        after(&mut it, 2, TALK, -25.0);
        after(&mut it, 1, TALK, -25.0);
        is(after(&mut it, 5, TALK, -45.0), 3.0);
    }
}

#[test]
fn short_applause_does_not_count_as_the_speaker() {
    for (words, applause) in [(3, 3), (8, 3), (8, 1)] {
        let mut it = rider();
        let before = after(&mut it, words, TALK, -35.0);
        after(&mut it, applause, None, -12.0);
        after(&mut it, 2, TALK, -12.0);
        // A rest of it is in the three seconds still.
        is(after(&mut it, 1, TALK, -13.0), before);
        assert!(after(&mut it, 5, TALK, -35.0) > before + 1.9);
    }
}

#[test]
fn what_was_softer_than_the_last_speaker_may_be_louder_than_the_next() {
    for (between, seconds) in [(None, 5), (SONG, 9)] {
        let mut it = rider();
        after(&mut it, 30, TALK, -19.0);
        after(&mut it, seconds, between, -24.0);
        let before = after(&mut it, 2, TALK, -24.0);
        is(after(&mut it, 1, TALK, -24.5), before);
        is(after(&mut it, 3, TALK, -38.0), before);
        is(after(&mut it, 1, TALK, -38.0), before + 1.0);
    }
}
