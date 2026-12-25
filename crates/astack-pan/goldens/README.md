# Golden files

Measured on REAPER 7.65 (offline renders) for iemmixer, taken over from its `goldens/s1b`. They are frozen: nothing generates them anew and nobody edits them. A test that misses them has found a changed sound; the limit is not loosened.

`laws.json` has the measured gains.

- `pan_law`: the gains have the direction atan2(gR, gL) = (p+1)*pi/4; the magnitude is a table (neither constant power nor a balance).
- `mono_downmix`: a mono destination gets vol * (gL*L + gR*R) / 2 on its first channel and nothing on the second.
- The others are renders of sends and tracks that the law has to give.
