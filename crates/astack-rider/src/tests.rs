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
};
const TALK: Heard = heard(0.9, 0.0, 0.0);
const SONG: Heard = heard(0.1, 0.8, 1.0);
const BAND: Heard = heard(0.0, 0.0, 1.0);
const QUIET_ROOM: Heard = heard(0.0, 0.0, 0.0);

const fn heard(speech: f32, singing: f32, music: f32) -> Heard {
    Heard {
        speech,
        singing,
        music,
    }
}

fn rider() -> Rider {
    Rider::new(&SETTINGS).unwrap()
}

/// So many seconds of one sound; the gain after them.
fn after(it: &mut Rider, seconds: u32, heard: Heard, loudness: f64) -> f64 {
    for _ in 0..seconds {
        it.second(heard, loudness);
    }
    it.gain_db()
}

#[track_caller]
fn is(gain: f64, wanted: f64) {
    assert!((gain - wanted).abs() < 1e-6, "{gain} dB, not {wanted}");
}

#[test]
fn a_kind_is_believed_when_it_lasts() {
    let mut it = rider();
    let mut until = |heard: Heard, kind: Option<Kind>| {
        (1..60).find(|_| {
            it.second(heard, -16.0);
            it.kind() == kind
        })
    };
    // Three of five seconds make it sure; after silence it has to last 3.
    assert_eq!(until(TALK, Some(Kind::Speech)), Some(5));
    assert_eq!(until(SONG, Some(Kind::Music)), Some(10));
    assert_eq!(until(QUIET_ROOM, None), Some(10));
    assert_eq!(until(BAND, Some(Kind::Music)), Some(5));
    assert_eq!(until(TALK, Some(Kind::Speech)), Some(10));
}

#[test]
fn what_is_heard_decides_the_kind() {
    let kind = |heard| {
        let mut it = rider();
        after(&mut it, 20, heard, -16.0);
        it.kind()
    };
    // A prayer over keys, a singer who speaks into the song, a choir.
    assert_eq!(kind(heard(0.8, 0.1, 1.0)), Some(Kind::Speech));
    assert_eq!(kind(heard(0.6, 0.7, 1.0)), Some(Kind::Music));
    assert_eq!(kind(heard(0.0, 0.7, 0.0)), Some(Kind::Music));
    // As sure of one as of the other, and as sure as not.
    assert_eq!(kind(heard(0.75, 0.75, 0.0)), Some(Kind::Music));
    assert_eq!(kind(heard(0.5, 0.5, 0.5)), None);
}

#[test]
fn a_word_into_the_song_changes_nothing() {
    let mut it = rider();
    after(&mut it, 60, SONG, -16.0);
    for _ in 0..5 {
        after(&mut it, 7, TALK, -16.0);
        assert_eq!(it.kind(), Some(Kind::Music));
        after(&mut it, 8, SONG, -16.0);
    }
    assert_eq!(it.kind(), Some(Kind::Music));
}

#[test]
fn a_soft_speaker_is_brought_to_the_near_end_of_the_range() {
    let mut it = rider();
    // Believed after 5 seconds, judged after 3 more.
    is(after(&mut it, 7, TALK, -26.0), 0.0);
    is(after(&mut it, 1, TALK, -26.0), 1.0);
    is(after(&mut it, 5, TALK, -26.0), 6.0);
    is(after(&mut it, 600, TALK, -26.0), 6.0);
    is(after(&mut rider(), 60, TALK, -10.0), -8.0);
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
    for (loudness, wait, way) in [(-30.0, 25, 0.2), (-10.0, 12, -0.3)] {
        let mut it = rider();
        after(&mut it, 60, TALK, -19.0);
        // Until the loudness is there; then the mean of 30 seconds is far off.
        after(&mut it, wait, TALK, loudness);
        let before = it.gain_db();
        is(after(&mut it, 5, TALK, loudness), before + 5.0 * way);
    }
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
fn silence_and_applause_change_nothing() {
    let mut it = rider();
    is(after(&mut it, 60, TALK, -26.0), 6.0);
    is(after(&mut it, 60, TALK, -50.0), 6.0);
    is(after(&mut it, 60, QUIET_ROOM, -60.0), 6.0);
    is(after(&mut it, 60, QUIET_ROOM, -8.0), 6.0);
    assert_eq!(it.kind(), None);
    // From just over the pause it counts again, to the end of what it may.
    is(after(&mut it, 300, TALK, -49.9), 12.0);
}

#[test]
fn the_first_song_is_led_slowly_up_and_quickly_down() {
    let mut it = rider();
    is(after(&mut it, 4 + 10, SONG, -20.0), 0.5);
    is(after(&mut it, 10, SONG, -20.0), 1.0);
    is(after(&mut it, 200, SONG, -20.0), 5.0);
    let mut it = rider();
    is(after(&mut it, 4 + 15, SONG, 10.0), -12.0);
    let mut it = rider();
    after(&mut it, 100, SONG, -14.0);
    after(&mut it, 60, SONG, -8.0);
    let before = it.gain_db();
    is(after(&mut it, 10, SONG, -8.0), before - 0.5);
}

#[test]
fn a_quiet_verse_falls_and_a_climax_stays() {
    let mut it = rider();
    after(&mut it, 150, SONG, -16.0);
    is(it.gain_db(), 1.0);
    // A verse 10 LU softer: the full passages are still those of the chorus.
    is(after(&mut it, 60, SONG, -26.0), 1.0);
    // Half a minute that is 4 LU louder.
    after(&mut it, 100, SONG, -16.0);
    is(after(&mut it, 25, SONG, -12.0), 1.0);
}

#[test]
fn a_song_that_goes_on_softly_is_lifted_only_in_its_full_passages() {
    let mut it = rider();
    after(&mut it, 20, SONG, -14.0);
    // 5 LU under the only full passage: left, until those are forgotten.
    is(after(&mut it, 50, SONG, -19.0), 0.0);
    assert!(after(&mut it, 100, SONG, -19.0) > 2.0);
    // 3 LU under it is no quiet passage, but its full ones are in the range.
    let mut it = rider();
    after(&mut it, 60, SONG, -20.0);
    let before = it.gain_db();
    is(after(&mut it, 10, SONG, -23.0), before + 0.5);
    // After 8 more seconds at 5 LU under them it waits.
    after(&mut it, 10, SONG, -25.0);
    let before = it.gain_db();
    is(after(&mut it, 10, SONG, -25.0), before);
}

#[test]
fn each_kind_comes_back_to_its_gain() {
    let mut it = rider();
    is(after(&mut it, 300, SONG, -18.0), 3.0);
    is(after(&mut it, 100, TALK, -28.0), 8.0);
    // A song that begins softly: back to 3 dB, not lifted, 1 dB a second.
    after(&mut it, 10, SONG, -18.0);
    is(it.gain_db(), 7.0);
    is(after(&mut it, 4, SONG, -18.0), 3.0);
    is(after(&mut it, 30, SONG, -18.0), 3.0);
    // The speaker: first to 8 dB, then where the new one belongs.
    after(&mut it, 12, TALK, -21.0);
    is(it.gain_db(), 6.0);
    is(after(&mut it, 10, TALK, -21.0), 3.0);
}

#[test]
fn a_short_song_does_not_spoil_the_gain_of_music() {
    let mut it = rider();
    is(after(&mut it, 300, SONG, -18.0), 3.0);
    is(after(&mut it, 100, TALK, -32.0), 12.0);
    // Music for 13 seconds, on the way from 12 dB; then speech, then music.
    after(&mut it, 13, SONG, -18.0);
    after(&mut it, 100, TALK, -32.0);
    is(after(&mut it, 40, SONG, -18.0), 3.0);
}

#[test]
fn a_change_lasts_fifteen_seconds() {
    let mut it = rider();
    // Judged from the fourth second on: twelve fast ones, then slow.
    let mut settings = SETTINGS;
    settings.most_db = 20.0;
    it.set(&settings).unwrap();
    is(after(&mut it, 4 + 15, TALK, -40.0), 12.0);
    is(after(&mut it, 1, TALK, -40.0), 12.2);
    is(after(&mut it, 100, TALK, -40.0), 20.0);
}

#[test]
fn it_waits_with_the_loudness_for_what_was_heard() {
    let mut it = rider();
    after(&mut it, 60, TALK, -19.0);
    is(after(&mut it, 60, QUIET_ROOM, -70.0), 0.0);
    // The room before the words does not count as a soft speaker.
    after(&mut it, 2, QUIET_ROOM, -26.0);
    assert_eq!(it.waiting, [-26.0, -26.0]);
    it.second(TALK, -30.0);
    assert_eq!(it.waiting, [-26.0, -30.0]);
}

#[test]
fn new_settings_are_gone_to_and_wrong_ones_refused() {
    let mut it = rider();
    is(after(&mut it, 60, TALK, -26.0), 6.0);
    let mut settings = SETTINGS;
    settings.most_db = 3.0;
    it.set(&settings).unwrap();
    is(after(&mut it, 60, TALK, -26.0), 3.0);
    let wrong: [fn(&mut RiderSettings); 6] = [
        |s| s.speech.from_lufs = -41.0,
        |s| s.speech.to_lufs = -20.1,
        |s| s.music.from_lufs = f64::NAN,
        |s| s.music.to_lufs = 0.1,
        |s| s.most_db = -0.1,
        |s| s.most_db = 20.1,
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
    is(after(&mut it, 60, TALK, f64::NEG_INFINITY), 6.0);
    is(after(&mut it, 60, heard(f32::NAN, 0.0, 0.0), -26.0), 6.0);
    assert!(after(&mut it, 60, TALK, f64::INFINITY).is_finite());
    is(after(&mut it, 200, TALK, -26.0), 6.0);
}

#[test]
fn nothing_is_allocated() {
    assert_no_alloc(|| {
        let mut it = rider();
        for heard in [TALK, SONG, QUIET_ROOM] {
            after(&mut it, 200, heard, -20.0);
        }
    });
    assert_eq!(violation_count(), 0);
}

/// So many seconds of one sound; the loudest it came out in them, in LUFS.
fn loudest(it: &mut Rider, seconds: u32, heard: Heard, loudness: f64) -> f64 {
    (0..seconds)
        .map(|_| it.second(heard, loudness) + loudness)
        .fold(f64::NEG_INFINITY, f64::max)
}

#[test]
fn a_loud_song_after_a_soft_one_does_not_begin_too_loud() {
    let mut it = rider();
    is(after(&mut it, 500, SONG, -26.0), 11.0);
    is(after(&mut it, 100, TALK, -19.0), 1.0);
    assert!(loudest(&mut it, 120, SONG, -13.0) < -11.9);
}

#[test]
fn a_song_that_breaks_out_of_a_soft_beginning_is_caught() {
    let mut it = rider();
    is(after(&mut it, 100, TALK, -29.0), 9.0);
    after(&mut it, 28, SONG, -26.0);
    after(&mut it, 20, SONG, -12.0);
    let out = it.gain_db() - 12.0;
    assert!(out < -9.4, "{out}");
}

#[test]
fn after_silence_it_may_be_another_speaker() {
    for (before, loudness) in [(-29.0, -15.0), (-12.0, -28.0)] {
        let mut it = rider();
        after(&mut it, 60, TALK, before);
        after(&mut it, 60, QUIET_ROOM, -70.0);
        after(&mut it, 30, TALK, loudness);
        let out = it.gain_db() + loudness;
        assert!((-20.1..-17.9).contains(&out), "{out}");
    }
}

#[test]
fn a_long_way_back_does_not_spoil_the_gain_of_music() {
    let mut it = rider();
    is(after(&mut it, 500, SONG, -2.0), -10.5);
    is(after(&mut it, 100, TALK, -32.0), 12.0);
    is(after(&mut it, 45, SONG, -2.0), -10.5);
}

#[test]
fn only_what_lasts_itself_is_believed() {
    for (first, then) in [(TALK, SONG), (SONG, TALK)] {
        let mut it = rider();
        after(&mut it, 60, first, -16.0);
        let kind = it.kind();
        after(&mut it, 7, QUIET_ROOM, -30.0);
        after(&mut it, 6, then, -16.0);
        assert_eq!(it.kind(), kind);
    }
}

#[test]
fn applause_after_clear_speech_is_not_taken_for_it() {
    let mut it = rider();
    is(after(&mut it, 60, TALK, -26.0), 6.0);
    // Its loudness is there two seconds before it is heard as no speech.
    after(&mut it, 2, TALK, -8.0);
    is(after(&mut it, 18, QUIET_ROOM, -8.0), 6.0);
    after(&mut it, 2, QUIET_ROOM, -26.0);
    is(after(&mut it, 60, TALK, -26.0), 6.0);
}
