S1 golden snapshots, frozen as the fixed palette reference (Brainstorm, 16 Dec 2026).
These are the files golden/node01_{huddy,matrix,fault}_128x40.{txt,styles.txt} as accepted at the end of S1
(mock telemetry). crates/app/tests/palette.rs fails if any render uses a colour (fg or bg) that is not in the
matching S1 .styles.txt legend. Do not regenerate these files.
