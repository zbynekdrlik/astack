# Changes

Each release says here whether the sound of a part changed and what an application has to do.

## 0.27.0

No sound changes. An `Aside` can be replaced while the mixer plays (#60).

- `Relay` is a `Beside` that holds the `Aside` that plays. Its `Handover`, in an ordinary thread, gives it the next one, after a panic or for a new network. The sound thread takes it at the beginning of a block, and the old one comes back to be dropped (`Handover::take_back`).
- There is no step, neither after a panic nor between two that both work. In between the dry sound is heard, at the level that the next one was given with `stand_in_at`: for one block when the next device has no delay, else until its delay has filled.
- Each `Aside` keeps a `Watch` of its own, so the counts begin anew.

What to do: nothing. Whoever wants to replace an `Aside` gives the graph a `Relay` around it.

## 0.26.0

No sound changes. A new part runs a device of ours in a thread of its own (#58).

- `astack-beside`: `Aside` takes anything that is an `Insert` and runs it beside the sound thread, as a `Beside` for the graph: several compute at once and each gives its block back within that block. They can share what is large, as the weights of a network, which processes cannot.
- One that is not done in time is passed over as a `DirectChain` is: with the dry sound at the level of `stand_in_at`, with fades, and for longer when it is late again and again. It still gets those blocks, so its memory of the sound has no hole, until it is eight of them behind.
- A panic in it is caught. From then on the dry sound is heard, nobody waits, and its `Watch` has the words of the panic. A crash that is no panic, and a program built with `panic = "abort"`, go down with it: that is what the processes of `astack-host` are for.
- A result that is no number is not heard, is counted, and the device begins again.
- The graph knows nothing of it but that it is beside: the device is not told `Insert::heard_at`, and an `Adjust` cannot be set by the mixer there. Who sets it does so by its own means.
- `Seat` says on which processors the thread runs and before whom. Without a word it has the rank of sound: the "Pro Audio" task of Windows, without that service time critical, and on Linux `SCHED_FIFO` where the account may have it. Where the rank is refused the thread runs all the same and `Watch` says so. It is not the `Room` of a chain, as the priority there is that of a whole process.

What to do: nothing. Whoever wants a device beside the sound takes `astack-beside` and gives an `Aside` to `Layout::beside`.

## 0.25.1

No sound changes.

- Plug-ins whose process does not end at once are back as soon as others (#56). The next process was started only when the one before it had ended, and Windows takes seconds for that while a window of a plug-in with graphics is open: a strip was without its plug-ins for 5.5 s. Now the old process ends beside the new one, also when it was itself such a next one and did not start. The same holds for racks. Only when the very first start of a `Door::open_at_once` fails, the next try still waits for its process to end.
- Such a process is still told as `Failure::Hung`, about a second after its sound stopped, and not as `Failure::Crashed`: until Windows has ended it, nobody knows more. So its plug-ins are missing for that second and the time they need to load. It takes longer when the plug-in was just being asked for something, as its settings.
- Dropping the `Keeper` waits for all of these processes, as it did, so nothing is left behind.

What to do: nothing.

## 0.25.0

No sound changes. A limiter for a sum comes in, made after Ableton Live's own (#54).

- `SumLimiter`: as Live's Limiter with its automatic release and its shortest look-ahead, one gain for both sides. Its settings are a gain in front and a ceiling. On a render of Live 12 at 96 kHz what is left over is 66 dB under the sound, and it is at most 0.01 dB from it, in stretches of 20 ms.
- It delays by 1.33 ms, 128 frames at 96 kHz as Live does, and states that as its latency. Switched off it lets the sound through with the same delay.
- The ceiling is that of the samples, as in Live. Between them a sound can be higher; `TruePeakLimiter` is for that.
- What was not measured cannot be set: a release of a fixed time, a longer look-ahead, the other modes, maximise, and the links between the sides.

What to do: nothing. For a chain of Live's Glue Compressor, Multiband Dynamics and Limiter take `Glue`, `Multiband` and `SumLimiter`.

## 0.24.0

- `Keeper::set(slot, which, at)` holds a setting of a plug-in at a value, by its title or its number (#49). The plug-in has it within a few blocks, and so has every process that is started again, whatever was saved. It waits for nobody, not even for a plug-in that loads or opens its window, so that whoever mutes a microphone can tell a plug-in with it. A title that the plug-in does not have is an error that says so (`HostError::NoSetting`), and so is one that two settings have (`HostError::ManySettings`). Behind a door that was opened at once the settings are not known before the plug-ins were loaded: until then everything is taken, and what the plug-in turns out not to have is told as `Event::NotSet`. A `turn` of the same setting afterwards is the newer will, and it is not held any more.
- On a Windows without its service for sound (MMCSS), a priority given in `Room` holds for the plug-ins of a `LiveChain` again (#52). Since 0.20.0 they were time critical there whatever it said, and so took turns with the application's own sound threads. Without a priority in `Room`, and in a `DirectChain` always, they still are time critical.
- A plug-in with a dialog open, as to choose a file, is not taken for one that hangs any more (#51). Such a dialog keeps the thread of the plug-ins that everybody asks, and ten seconds after the next question their process was ended, one second after a plug-in was switched. Now the sound goes on and the question fails with the new `HostError::Busy`, after a second at first and at once while the dialog is still there. That holds for `save`, `knobs`, `words`, `turn`, `has_window` and `open_window`. `close_window` takes the window off the screen after a second at most and closes it after the dialog, and `set_plugin_on` is heard at once.
- A window that is not there ten seconds after `open_window` does not end the process either. The call fails with `HostError::Busy`, and the window is closed when it comes.
- The process is still ended when the sound stops, and when the plug-ins were too late, had to begin again and do not listen for that.
- `astack_window::Window::close` asks a window to close, from any program.

What to do: who matches every `HostError` adds `Busy` (ask again later, and tell the person that a dialog may be open), `NoSetting` and `ManySettings`, and who matches every `Event` adds `NotSet`.

## 0.23.0

No sound changes. Two compressors for a sum come in, made after Ableton Live's own (#35).

- `Glue`: as Live's Glue Compressor. It is the circuit that Live's is: the level is taken behind the compression and the soft clip. On renders of Live 12 at 96 kHz it is at most 0.13 dB from it, in stretches of 20 ms. At 48 kHz it sounds the same, but for a steady tone whose wave is a small whole number of samples, which comes out up to 0.6 dB off at 8 kHz and up to 2 dB at 12 kHz, as its phase is. What was not measured cannot be set: the ratio is 4 to 1, the attack 1 or 30 ms, the release 0.6 s or automatic.
- `Multiband`: as Live's Multiband Dynamics with the soft knee and its level taken as power. Three bands, each lowered over its upper threshold and raised under its lower one. On renders of Live 12 it is at most 0.09 dB from it. The ratios are the numbers that Live's file of a set has: -0.75 is 4 to 1.
- Both state no delay, as in Live, and take a few hundredths of the time of a block of 128 frames at 96 kHz.

What to do: nothing. Whoever reads the settings out of a set of Live finds them under the names `AboveThreshold`, `AboveRatio`, `BelowThreshold`, `BelowRatio`, `InputGain` and `Gain` of each band.

## 0.22.1

- A program that is killed left the file of each of its doors behind, in `/dev/shm` and so in memory, or in the folder for temporary files on Windows. The next `Door::open` of any program of the same user clears them away (#44). Files that 0.22.0 or older left are not touched: they are gone from `/dev/shm` when the computer starts again, and on Windows they can be deleted by hand (`astack-door-…` in the folder for temporary files).
- `Keeper::status` has the process as soon as `Keeper::events` tells of it, and has none as soon as a failure is told that ends it (#48). It came up to a moment later.
- The process that looks into the file of a plug-in runs in the chain's `Room` too (#48). Since 0.21.0 it may run beside the sound, each time a plug-in that cannot be loaded is tried again.

What to do: nothing.

## 0.22.0

- A chain is looked after while the window of one of its plug-ins opens (#44). A process that ends or hangs meanwhile is started again as fast as ever, and `Keeper::open_window` fails with `HostError::Down`. An opening has ten seconds; it had sixty. `Keeper::set_plugin_on` does not wait for the window, except with a rack.
- `Keeper::end`: ends the plug-ins' process from any thread, also while another one waits in `open_window`.
- **The sound of a player changes at the end of what it is fed** (#45): it goes out over the last 5 ms instead of breaking off, and comes in again over 5 ms. So a feed that is interrupted is no click. Whoever feeds a player stays more than 5 ms ahead of it. One that ran dry waits until it is 10 ms further ahead than what comes at a time, or has no more room, or until nothing came for 100 ms. A file that ends in silence sounds as before.

What to do: nothing. A thread that an application has only to open windows can go, if it does not mind waiting for them.

## 0.21.0

No sound changes. A chain within the block is there before its plug-ins are, so one that cannot be loaded does not keep a whole mixer silent (#42).

- `Door::open_at_once`: the door and its keeper are there at once, and the plug-ins are loaded meanwhile. Until they run, the sound goes on as loud as `stand_in_at` says, and then they fade in. When they cannot be loaded, the keeper tells why (`Event::Failed` with `Failure::NotStarted`) and tries again as after a crash. `Keeper::names` is empty until the first success; `set_on` and `set_plugin_on` hold for the plug-ins that come. `Door::open` waits for them as before.
- `Direct::names`: what each plug-in is expected to call itself, without its version. Another one in its file is not loaded (`HostError::OtherPlugin`).
- `Keeper::set_plugin_on` waits for no start of the plug-ins' process any more, neither the first nor a later one, which took a minute with a plug-in that hangs in it. The switch holds when they run.
- The next one can go through a door as soon as the last one left it. While the same program was just starting a process, it was told that somebody else is in it.

What to do: whoever makes a `Direct` adds `names: vec![]`. A `match` over all of `HostError` gets one more case.

## 0.20.0

No sound changes. One plug-in of a chain is switched on and off while the others play on (#40), and plug-ins come first on a Windows without its service for sound (#33).

- `Keeper::set_plugin_on(slot, on)`, for every kind of chain: a fade of 10 ms, and the way through the chain stays as long as it is. The plug-in goes on working while it is off, so that it is heard at once as it should be; should it be late or crash meanwhile, that harms the chain as ever. A process started again has each one as it was switched last, also when that was while there was none.
- `Direct::off`: those that are off from the first block on, never heard before.
- Plug-ins are computed before all ordinary threads on a Windows whose service for sound (MMCSS) is switched off too, as on a computer whose DAWs it troubles. The thread is time critical there; before, it ran like any other and only a warning said so. It holds for every chain, a `LiveChain` too.
- `astack-probe direct`: its sound thread does the same, and `--slow 20` lets the clock go 20 times slower, so that the time of every block is seen and not only that it was missed.

What to do: whoever makes a `Direct` adds `off: Vec::new()`. An application's own sound thread needs a priority of its own on such a Windows, where no driver gives it one.

## 0.19.0

No sound changes. New is `astack-graph`, the graph of a mixer (#34), for the hall's mixer first.

- A `Layout` says what there is: inputs, players, buses, their rows of devices, what is sent where, outputs and listeners. `build` works the order out once, or says which strips make a circle, and gives the `Engine` for the sound thread and the `Control` for the others.
- Every strip is the same: trim, devices, fader with pan, mute. Whatever takes sound from it names a `Place`.
- `Plan::Early` waits for nobody. `Plan::Together(frames)` brings every way to the same moment after its stamp, in the buses too.
- A `Change` is made whole from one sample on or not at all. A fader moves within 10 ms, `fade` evenly in dB over any time until something else is written to it.
- Devices that compute beside the sound thread, as a `DirectChain`, are handed their blocks together and waited for together; `Engine::waves` says how many times in a block.
- One that must cost nothing of a block's time is taken in the next block instead (`Layout::beside_later`), a block later.
- A key can be taken from the block before, for what hears the loudspeakers.
- 21 inputs, 3 buses and 7 stereo outputs take 0.05 ms of a block's 1.33 on a server of ours, without what the devices cost.

`astack-core` has two traits more: `Adjust`, a device that is set by one value (the equaliser, the compressor and the gate have it), and `Beside`, one that computes beside the sound thread. `DirectChain` of `astack-host` is a `Beside`.

`astack-testplug`: `install` finds the plug-in with the newest cargo too, which gives everything it builds a folder of its own (seen with 1.101; 1.98 is not concerned).

What to do: nothing.

## 0.18.0

No sound changes. New in `astack-host` is a chain that adds no delay, for a hall's mixer (#33).

- `DirectChain` gives a block back within its own time: `hand` gives it to the plug-ins and does not wait, `take` waits for it up to a moment that the application says. Nothing is late but by the plug-ins' own delay. Several chains are handed their blocks first and taken then with the same moment, so they compute beside each other.
- `Door::open` starts the plug-ins in the program that looks after them, and gives a `Door` (text by `serde`) and a `Keeper`. `DirectChain::enter` takes the door in the program with the sound, which so starts no process, as one with an ASIO driver must not. Both may be one program.
- `Direct::key`: a plug-in can have a second input beside the sound, for example what comes out of the loudspeakers.
- `DirectChain::stand_in_at`: how loud the dry sound is where the plug-ins are missing. Switched off by `Keeper::set_on` it is heard as it is.
- Plug-ins that are late again within a second are left out for a while, which doubles up to a second, so that the sound does not go back and forth. A single block that is late costs that one.
- Settings are read and turned while it plays as with every chain, by the `Keeper`. `Keeper::set_on` works at once here, whatever moment it is told.
- `astack-probe direct` measures chains with the plug-ins given: how long the way there and back takes, and how many blocks were missed, also beside busy threads (`--busy`) and with processors of its own for each chain (`--processors 8,9 --processors 10,11`). Seven chains with the test plug-in took 41 us of a block's 1333 for half of all blocks.
- `astack-testplug`: a second input when `ASTACK_TESTPLUG_KEY` is in its environment. `install` finds the plug-in also when the crate is taken by a tag, where cargo gives the library another name (#38); with 0.17.0 it did not.

What to do: nothing for who has a `LiveChain`, whose sound is the same to the bit.

## 0.17.0

No sound changes. The hosting of plug-ins and their windows come here from smixer 0.30.2, as they are there (#33). The next version adds a chain that is done within the block it got, for the hall's mixer.

- `astack-host` (`sx-host` there): chains of bought plug-ins with their saved settings, each in a process of its own. `LiveChain` for the sound thread, `Keeper` beside it, `SteadyChain` and `Chain` for files, `Home::Rack` for plug-ins of another system under Wine.
- `astack-window` (`sx-window`): pictures of a plug-in's window and a hand in it, on Windows and X11.
- `astack-probe` (`sx-probe`) is a tool in a crate of its own, so that `clap` and `astack-loudness` do not come with the host. Built by `cargo install --git https://github.com/zbynekdrlik/astack --tag v0.17.0 astack-probe`.
- `astack-testplug` (`sx-testplug`): the plug-in for tests.
- `plughost` and `plughost-helper` 0.6.2 with our changes are in `vendor` and come with `astack-host`: an application needs no `[patch.crates-io]` of its own for them.
- `astack-home` is a program that does nothing but have plug-ins at home, for a rack.

What to do, in smixer: take the four by the tag, delete `crates/sx-host`, `crates/sx-window`, `crates/sx-testplug`, `vendor` and the patch. The names that are seen from outside are others: the variables `ASTACK_TESTPLUG_WINDOW`, `_SAID` and `_SILENT`, and the vendor and name of the test plug-in. The engine's program and the one of its racks have to be of the same version, as before.

## 0.16.0

No sound changes, and the gains of `astack-rider` stay but for one second more that is left out of speech right after another sound. New is the number it should be told for speech (#23).

- `astack-loudness`: `LoudnessWindow::words()` is the loudness of the words in the last three seconds, with the gates of BS.1770, so a pause between them does not count, however loud somebody speaks. It costs no more memory.
- `astack-rider`: told the short-term loudness, which has the pauses in it, speech ends louder than its range by EBU R 128: in 9 read sermons by 0.4 to 1 LU, in 8 live ones by 0.4 to 3.3. Told `words()` it is at most 0.2 in the read ones and at most 2.2 in the live ones, where the speaker shouts and whispers and the rider leaves some of that.
- `astack-rider`: of speech right after a louder sound, as music or applause, the first three seconds are left out instead of two, as the third may still hold a rest of that sound. Else a speaker 20 LU softer than it would be led down for some ten seconds when the rider is told `words()`. After a silence, or when only the word of the application flickers, it is two as before. So that the rider knows, it is to be told the loudness of applause too, with nothing as the kind.

What to do: hand `Rider::second` the `words()` of the speaker instead of `short_term()` while it is told speech; music stays with `short_term()`. Speech becomes softer by the difference, so a range that was moved to make up for it goes back to what is wanted. A loudness that is compared with another one, as the speaker's with the whole stream, should be of the same kind on both sides.

## 0.15.0

No sound changes, but the gains of `astack-rider` do where somebody becomes much louder without a pause (#23).

- What comes out more than 4 LU over the range for speech goes down at 1 dB a second. Before, it took the usual 0.3 dB.
- Who is more than 6 LU louder than the last five minutes, in six of 8 seconds and over the range, is another speaker and is brought in like one. A shout or a cough is not. When the softer one before is back within five minutes, that one is known and is led back at the usual 0.2 dB a second, without the louder one counting. Somebody 10 dB louder is in the range after some 10 seconds instead of 20 or, with `mood`, minutes. What `mood` leaves in the two services is the same.
- `Rider::at(settings, gain_db)` goes on from a gain that is given already, as after a restart.
- A thump or a shout does not count for how loud somebody speaks. Before, three seconds 20 LU too loud took 9 dB from the speaker within half a minute, now 4.
- In 400 made-up programmes of 15 minutes with two speakers, gaps and thumps the words were more than 5 dB too soft for 5 % of the time instead of 9, and too loud for 0.6 % instead of 1.0 (`mood` 0).
- Not known without a pause: a softer speaker who has not spoken before the louder one, as it may as well be the same one in a prayer, one less than 6 LU louder, and a loud one who is back after a softer one of less than some minutes. They are led as before.

What to do: nothing. An application that began a new rider for a louder speaker can leave that to this one; doing it for each loud second costs what `mood` keeps.

## 0.14.0

No sound changes, and the gains of `astack-rider` stay the same as long as `mood` is 0. New is how much of the mood it leaves in speech (#23).

- `astack-rider`: `RiderSettings` has `mood`, from 0 to 1. At 0 speech is judged by its last 30 seconds as before: on the loudness curves of two services less than half of a difference between soft and loud that lasted three minutes was left. At 0.5 some three quarters are left, at 1 four fifths or more, because the last five minutes count. Louder than 3 LU over the range it does not stay. The general loudness is held a little less closely: 2 % of the time more than 3 dB beside the target at 0, 4 to 6 % at 0.5, 7 to 13 % at 1, where it was 90 % without the rider.
- After five seconds told as nothing it may be another speaker, who is brought into the range as before.

What to do: whoever builds `RiderSettings` in Rust adds `mood: 0.0` for the gains of before. Stored settings without it are read as 0.

## 0.13.0

No sound changes. New is the spectrum of a sound for a picture, as the mastering page of smixer shows it (#28).

- `astack-spectrum`: `Spectrum` takes a stereo sound in blocks and tells its level in 57 bands of a sixth of an octave, 31 Hz to 20 kHz, over about the last second. A tone at full scale in both channels is 0 dB in its band. Two of them, before and behind the processing, are comparable band by band when they are made or restarted together. `middle(band)` gives a band's frequency.
- Two of them together took 0.4 to 0.8 % of a core at 48 kHz and 0.9 to 1.2 % at 96 kHz on a busy machine, but some milliseconds at once, so they belong beside the sound thread. The example `cost` measures it.

What to do: nothing.

## 0.12.0

No sound changes. New is the first part that decides as an engineer at the fader does, by rules and without training (#23).

- `astack-rider`: the application tells `Rider` each second what is happening, speech or music or neither, from what it knows (the scene, the player of the songs, the mutes), and how loud the sound was before the gain. `Rider` says which gain it would give. Speech and music have a range each. In speech it follows the speaker; in music the full passages count, so a quiet verse stays quiet and a climax loud, up to 3 LU over the range; else it stays.
- Tried on loudness curves, not yet by ear: on two services with a speaker at -25 LUFS and a range around -19, speech was more than 3 dB off for 1.5 % of the time at most instead of 90 %, with 1.3 dB of movement a minute. In quiet passages of music, on four recordings, it added 0 to 1.1 dB a minute, an automatic with a fixed number 5 to 28. Where one speaker is 20 dB louder than the next it was still off for 14 to 40 % of the time.
- Log its gain beside the engineer first.

What to do: nothing.

## 0.11.0

No sound changes. New is the first part that runs a trained network (#23).

- `astack-hearing`: `Listener` tells each second how much speech, singing and music there was, each from 0 to 1 as the mean of how sure it was; ask for five seconds rather than one. The input may be soft or hot. A prayer over soft keys is speech and music, a band alone only music, applause none of them. It speaks of the second that ended 1.6 seconds ago.
- The network is FireRedVAD's model for audio events, written out in Rust without a library for networks, its numbers unchanged. It is under the Apache License 2.0 only: whoever takes this part ships `LICENSE` and `README.md` of `crates/astack-hearing/model` with the application. The other parts stay as they were.
- It makes an application 2.4 MB bigger. It allocates nothing after it is made, but it belongs beside the sound thread.
- The example `listen` runs it over a recorded file.

What to do: nothing.

## 0.10.0

No sound changes. New is the first part that takes routine work off the sound engineer (#20).

- `astack-align`: `Finder` hears two inputs while they run and tells how much later the second one hears the same sound. It answers after 15 seconds of common sound and twice the largest offset looked for, sees a change after three windows of 5 seconds that say something, and tells nothing where the two have nothing in common. It says how many windows agree, whether the sound is upside down, and how long no window agreed on it. Its documentation names what it cannot know: sound that comes by two ways, exact loops, two talkers in turn.
- It computes beside the sound thread, not in it, and changes no sound. What is done with the offset is the application's matter: it is the time at which the sound arrives, the way through the air included.
- The example `offsets` runs it over recorded files, one channel each.

What to do: nothing.

## 0.9.0

No sound changes. New is the second of our own parts for mastering (#8).

- `astack-leveller`: `Leveller`, an `Insert` that brings the passages of a programme to one loudness. It hears them half a second ahead, so it goes down before a loud entry, and it leaves an ordinary clap to the limiter. It adds 500 ms of delay. Settings: the target in LUFS and how far it may go, in dB.
- Up to -50 LUFS is a pause for it, and its gain stays. Louder sound 10 LU under the programme is believed after about 7 seconds, 20 LU under it after about 18. At the beginning the target stands for the programme: less than 20 LU under it is believed at once, softer sound after about 11 seconds. So long a room of -45 LUFS stays down, and so long a soft voice after a loud band waits; short loud calls into soft speech make it wait anew. A slow fade-out is partly undone.
- A single short hit hardly moves it as long as it is, measured over 400 ms and with the gain, not more than 10 LU over the target. A stronger one lowers the sound from some 0.4 s before it to 0.4 s after it, and one of more than 200 ms for some seconds. Hits that come again, as of a drum, count as the programme: two loud claps within three seconds, or a shout, lower the soft speech after them by up to 10 dB for some seconds.
- An entry of mere drums after soft speech is caught in part only; the limiter carries the rest for some three seconds. Single words with seconds between them come out 3 dB too loud in a room of -45 LUFS, very short ones 6 to 9 dB.
- `astack-loudness`: `LoudnessWindow::without_hits`, the loudness of 400 ms without a single hit.
- `astack-core`: `Ahead`, the wait of a look-ahead, which was inside `astack-dynamics`.

What to do: nothing. It belongs on a submaster, in front of the limiter. It cannot tell a quiet prayer from a microphone that is too low: how far it may go is what limits a wrong guess.

## 0.8.0

No sound changes. New is the first of our own parts for mastering (#8).

- `astack-dynamics`: `TruePeakLimiter`, for the end of a programme. It may work all the time, keeps the sound under its ceiling between the samples too (to 0.2 dB for sound up to 20 kHz), and adds 10.5 ms of delay at 48 kHz and 10.25 ms at 96 kHz. How much it limits is set by the level in front of it.
- `astack-core`: `TruePeak`, the detector behind it, also for a meter.
- `Limiter` stays as it is: it is the safety net that does nothing in normal use.

What to do: nothing. Before it takes the place of another limiter, compare the two blind and at equal loudness.

## 0.7.0

No sound changes. In `astack-pan` nothing plays on REAPER's pan law any more (#1), since iemmixer 3.4.0 plays on constant power.

- `reaper` keeps `to_constant_power`, which moves the volumes of an old mix over, and `gains`, which says what is moved.
- Gone: `reaper::StereoGain`, `reaper::Reaper`, `reaper::send_gains`, `reaper::mono_downmix`, `reaper::MAGNITUDE`, `Law`, `StereoGain` at the root and `constant_power::ConstantPower`.

What to do: who takes `constant_power` and the `mono_downmix` at the root already changes nothing. Who still plays on `reaper` does two things together, or sounds at a side get up to 3 dB louder:

- multiply each stored volume that has a pan once by `reaper::to_constant_power(pan)`;
- take `constant_power::StereoGain` for `reaper::StereoGain`, and the volume times `constant_power::gains(pan)` for `send_gains`.

## 0.6.0

The sound of `Gate` changes (#13); the settings and all other parts stay as they are. It measures and moves as Ableton Live's gate does, as smixer measured beside Live 12: the error of the gain falls from 0.3 to 4.9 dB to 0.01 to 0.11 dB, for tones, pulses, bursts and speech.

- It goes by a smoothed power, which rises in 3 ms and falls in 11 ms, and no longer by the peak of each frame. So a tone of 1 kHz opens it when its peak is 1.5 dB over the threshold, sound with sharper peaks, as speech has, later than that, and a pulse of one frame only when it is some 25 dB over it (at 96 kHz).
- After loud sound it closes later, for the power has to fall first: with a threshold of -40 dB and a return of 6 dB, 66 ms later after a level of -20 dB, 117 ms after full scale. The hold comes after that, as before.
- The gain moves in the gain itself, no longer in decibels. It opens from a deep floor sooner and closes to one more slowly: with a release of 100 ms it is half way down, in dB, after 102 ms at a floor of -10 dB, 240 ms at -40 dB and 690 ms at -120 dB. That was 69 ms at any floor.
- A frame that is infinite or no number is left out. A finite one that is far too loud still holds the gate open for some time, so sanitise the sound first, as before.

What to do: nothing in the code. Listen to each gate that was tuned by ear on the old one: its threshold may have to go down and its release be shorter. Settings taken over from Live are right as they stand; only the key of a keyed gate is worth measuring, since smixer found that Live hears it 2.5 dB louder there than the one it is given.

## 0.5.0

The sound of `Compressor` changes when it has a look-ahead; without one it is bit for bit the same (#11). No other part changes.

- `Compressor` lets go at once, as Ableton Live's does. Until now it kept what a peak asked for until the peak was heard. smixer measured both on the same sound beside Live: claps far over the threshold differ from Live's by -46 dB instead of -21 dB, the noise of a hall by -47 dB instead of -39 dB.
- So a compressor with an infinite ratio is no wall that nothing passes: a short peak comes out over the threshold, with a look-ahead of 10 ms and a release of 100 ms by a tenth of its reduction (1 dB of 10), and by more when it is too short for the attack. Where nothing may come over a level, put a `Limiter` behind it.

What to do: nothing in the code. Listen to compressors with a look-ahead; short peaks come out louder.

## 0.4.0

The processing of smixer's `sx-dsp` comes here (#2). No part that was here sounds different.

- `astack-dynamics`: compressor, gate and safety limiter
- `astack-loudness`: momentary and short-term loudness (BS.1770), and that of the voice alone
- `astack-delay`: the delay line that goes by media time
- `astack-eq`: `settings`, bands set by Hz, dB and Q, and `Equaliser`, which takes them and is an `Insert`
- `astack-core`: the trait `Insert`, `Choice` and `is_due` for what changes at one moment of the stream, `SettingError`

Nothing to do for who takes the parts of 0.3.0 already.

Coming from `sx-dsp` of smixer v0.11.0, the sound is bit for bit the same, but for an equaliser while it changes: `sx-dsp` has the filter of `iem-dsp` v3.3.12. A band that moves no longer clicks (0.3.0), and one may take another shape while it plays; after the change both are the same again.

| `sx_dsp::` | now |
|---|---|
| `Insert`, `Choice`, `is_due`, `SettingError`, `ramp`, `meter`, `sanitize` | `astack_core::` the same |
| `Compressor`, `Gate`, `Limiter` and their settings | `astack_dynamics::` the same |
| `Equaliser`, `EqualiserSettings`, `BandSettings`, `Shape` | `astack_eq::settings::` the same |
| `LoudnessWindow` | `astack_loudness::` the same |
| `Delay` | `astack_delay::` the same |
| `pan` | `astack_pan::constant_power::gains` |
| `Device`, `DeviceSettings` | stays with the application |

`set` of a device gives a `Result` now: settings out of range change nothing.

What `sx-dsp` did wrong and is mended here:

- One infinite sample silenced a compressor for good, and any broken one let peaks next to it through a wall.
- One broken sample left a `LoudnessWindow` without a loudness for good.
- `CompressorSettings::reduction_db` panicked at a knee under 0.
- A `Delay` at a rate under 1000 gave no numbers, and a `Limiter` with a negative ceiling could panic.

An equaliser still keeps a broken sample until `restart`: send the sound through `astack_core::sanitize` first.

## 0.3.0

The sound of `astack-eq` changes while a band moves; at rest it is bit for bit the same.

- A band that moves far in one go, a low shelf above all, no longer clicks (#6). Its filter is still designed every 16 samples, now for where the band is going, and all of it glides there.
- `astack-pan`: `StereoGain` works for either law, as `constant_power::StereoGain` and `reaper::StereoGain`; `mono_downmix` belongs to none. The names in `reaper` stay.
- `astack-core`: `Ramp::left` and `Ramp::ahead`.

Nothing to do for an application.

## 0.2.0

The sound of `astack-eq` changes at its edges, nowhere else (#4). Settings that move in blocks of whole 16 samples, keep the kinds of their bands and stay above -30 dB sound bit for bit as before.

- A steep shelf deeper than about -30 dB no longer overshoots by more than 1.25 dB, and below -43 dB it no longer rings for ever.
- Another kind of band, and a bell that goes to gain 0 or leaves it, fades from the old filter to the new one over 20 ms. It clicked or muted the sound before. Where the two filters turn the phase of a tone against each other, the tone gets quieter in the middle of the fade: in 40 of 10,416 changes that were tried by more than 6 dB, for some milliseconds.
- A notch (a bell at gain 0) that moves stays a notch on its way.
- Settings that come more often than every 16 samples are heard at once, not only when they stop.

Not mended yet: a low shelf that moves by some 24 dB in one go clicks (#6), as before.

Nothing to do for an application.

## 0.1.0

The first parts, taken over from iemmixer's `iem-dsp`. The sound is the same: on the same input astack gives bit for bit what `iem-dsp` of v3.3.12 and v3.3.17 gives.

- `astack-core`: ramps, peak meters, the guard against broken samples
- `astack-eq`: the equaliser that sounds as ReaEQ, and its response curve
- `astack-pan`: `constant_power`, the law for anything new, which smixer has as Ableton Live's; `reaper`, the law of iemmixer, and its mono downmix. Both put a sound in the same place. `reaper::to_constant_power` gives the factor by which a stored volume moves to the first law without a change that is heard

Only settings that are no number are treated otherwise: a volume that is not finite no longer reaches the sound of `StereoGain`, and `response_db` leaves out what the equaliser does not take.

Known faults of the equaliser, as in `iem-dsp`, are in #4: keep a shelf above -40 dB, do not move a bell at gain 0, change settings at most every 16 samples, and expect a click when a band changes its kind.

Coming from `iem-dsp`, only the paths change:

| `iem_dsp::` | now |
|---|---|
| `ramp`, `meter`, `sanitize` | `astack_core::` the same |
| `eq` | `astack_eq` |
| `pan` | `astack_pan::reaper` |
