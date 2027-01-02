# vendor

Code of others that astack needs changed. It goes as soon as they have the change.

## plughost-helper 0.6.2

From crates.io, of <https://github.com/emulette/plughost> at
`a6a7b15d1ba45eab4de1670f25b2a17d64953661`, `crates/plughost-helper`, under the
MIT licence or the Apache licence 2.0. One constant in `src/editor/windows.rs` is
changed, in the import and in `DpiContext::enter`:

```diff
-DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2
+DPI_AWARENESS_CONTEXT_UNAWARE
```

plughost makes the window around a plug-in as one that knows of scaled screens,
and tells the plug-in the scale. The plug-ins in use are made with JUCE 6.1.6:
such a one draws as large as it is told, but takes the place of a press as if the
screen were not scaled, so on a screen of 125 % a press hit something a quarter
further to the right and down (smixer#7). Now nobody in the plug-ins' process
knows of the scaling: Windows tells all of them the same places, and enlarges the
window on the computer's own screen. `astack-window` counts places as that window
does. `a_plug_in_and_its_window_know_nothing_of_a_scaled_screen` in `astack-host`
notices when the change gets lost.

A realtime worker takes its quanta from a program other than the one that looks
after the plug-ins while a `Source` is installed (#33). So a program with an ASIO
driver, which must start no process, has its sound go through plug-ins within the
block. Everything else of a helper stays as it is, its commands, its priority and
its answers:

- `src/process/source.rs` is new: `Source`, `Done` and `install`, which
  `src/lib.rs` gives out.
- `src/process/realtime.rs`: where a source is installed, `work` asks that one
  instead of the ring, a quantum at a time with the commands in between.

Where Windows' service for sound (MMCSS) is switched off, as on a computer whose
DAWs it troubles, the worker becomes time critical instead of running like any
other thread (`src/process/realtime/schedule.rs`), unless the process said before that
it keeps its class: `keep_class` in `src/process/realtime.rs`, which `src/lib.rs`
gives out (#52).

The thread that reads the requests makes a switch of a plug-in itself, as the
main thread may be at a window or in a dialog (#44, #51): `src/meanwhile.rs` is
new, with its calls in `src/lib.rs`, `src/host.rs`, `src/host/bypass.rs` and
`src/host/realtime.rs`, and `Work::Switch` in `src/process.rs` and
`src/process/realtime.rs`.

The tests of a chain within the block (`astack-host`, `tests/direct.rs`) notice
when one of them gets lost.

## plughost 0.6.2

From crates.io, of the same commit, `crates/plughost`, under the same licences.
Its callback never waits, which is right for an audio callback. In a rack
(smixer#50) no audio callback calls it but a thread that hands on what the engine sent
and has time until the engine looks for it. So there is a latency of 0 quanta,
with which a callback plays its own output, and `RealtimeEndpoint::wait_while`,
which says how long it may wait for that. Without latency there are no callbacks
that play nothing after a new start, so `RealtimeEndpoint::generation` tells of it:

- `src/realtime/endpoint.rs`: the field `wait`, the functions `wait_while` and
  `generation`, and in `serve` the loop between handing a quantum over and reading
  an output.
- `src/chain/realtime.rs`: a latency of 0 is taken; it has all lanes, and its
  deadline is its patience.
- `src/realtime.rs`: `RealtimeConfig::patience` and the words about it.
- `src/chain.rs` and `src/helper.rs`: `Chain::ask` and `Chain::answer`, which do not
  wait, so that somebody looks after the chain while a window opens (#44), and
  `Chain::calling`, which plug-ins its two threads are in.
- `src/helper.rs`, `src/chain.rs` and `src/errors.rs`: an answer that does not come
  in time leaves the helper as it is when that was asked for, and is thrown away
  when it comes (#51): `Chain::set_patient`, `is_behind`, `catches_up`, `is_free`, `tell` and
  `Error::Busy`.
- `src/helper/process.rs`, `src/helper.rs`, `src/chain.rs` and `src/chain/recovery.rs`:
  who ends a helper does not wait until it has ended, as a canceller, a call that ran
  out of time and a recovery that failed did (#56). The thread that watches for its
  exit reaps it, and the last of the chains that recovered from each other waits for
  all of these threads (`Leaving`). `Chain::is_ending` tells of a helper on its way.
  In `src/scan/execute.rs` only a call has one argument more.
- `src/scan/mod.rs`: `Scanner::inspect_controlled`, a look into a file in the
  background that can be stopped, so that the end of a program does not wait for a
  plug-in that never loads (#42, the last test of `tests/direct.rs`).
- `src/chain.rs`: `Chain::set_control_timeout`. A plug-in that starts may take
  longer for an answer than one that runs, which nobody looks after meanwhile.

The tests of a chain in a rack (`astack-host`, `tests/live`) notice when it gets lost.
