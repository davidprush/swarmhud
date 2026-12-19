#!/bin/bash
# S10 Pass 10: build tools/fleet/swarmhud-s10-payload.tgz (a NEW plain file; the frozen S9 payload is only read).
#   swarmhud-s10/bin/swarmhud          release build with 'swarmhud fleet ...' (HUD and every existing flag unchanged)
#   swarmhud-s10/bin/swarmhud-s10-net  release build with fit + remote-admin
#   swarmhud-s10/bin/swarmhud-s8-net   copied byte-for-byte from the frozen S9 payload (76c603cf...), so the live S9 node
#                                      binary, its code signature and its firewall rule stay valid (full S8/S9 compat)
#   swarmhud-s10/SHA256SUMS, swarmhud-s10/README.txt
# Pass 10 firewall fix: S10 binaries (swarmhud, swarmhud-s10-net) are ad-hoc signed with DISTINCT identifier
# com.davidrush.swarmhud.s10.node so macOS 27.2 socketfilterfw (which keys rules by signing identifier) adds an
# independent rule for swarmhud-s10-net without colliding with S9's swarmhud-s8-net (com.davidrush.swarmhud.node).
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH=$HOME/.cargo/bin:$PATH
S9P=tools/fleet/swarmhud-s8-payload.tgz
S9PIN=76c603cf490dd2b92a9e466086463d75b5be7e53fa19c12edf93cc657dd87ac3
OUT=tools/fleet/swarmhud-s10-payload.tgz
ID_S10=com.davidrush.swarmhud.s10.node
ID_S9=com.davidrush.swarmhud.node
[ "$ID_S10" != "$ID_S9" ] || { echo "STOP: S10 signing identifier must differ from S9"; exit 1; }
[ "$(shasum -a 256 "$S9P" | cut -d' ' -f1)" = "$S9PIN" ] || { echo "STOP: frozen S9 payload sha mismatch"; exit 1; }
nice -n 10 cargo build --release --workspace --offline
W=$(mktemp -d /tmp/s10payload.XXXXXX); trap 'rm -rf "$W"' EXIT
mkdir -p "$W/s9" "$W/swarmhud-s10/bin"
tar -xzf "$S9P" -C "$W/s9"
cp target/release/swarmhud target/release/swarmhud-s10-net "$W/swarmhud-s10/bin/"
cp "$W/s9/swarmhud-s8/bin/swarmhud-s8-net" "$W/swarmhud-s10/bin/"
for b in swarmhud swarmhud-s10-net; do codesign --force -s - -i "$ID_S10" "$W/swarmhud-s10/bin/$b" 2>/dev/null; done
for b in swarmhud swarmhud-s10-net swarmhud-s8-net; do
  f=$W/swarmhud-s10/bin/$b
  want=$ID_S10
  [ "$b" = swarmhud-s8-net ] && want=$ID_S9
  CS=$(codesign -dv "$f" 2>&1 || true)  # Pass 9b: no codesign|grep -q pipe (pipefail SIGPIPE false failure)
  grep -qx "Identifier=$want" <<< "$CS" || { echo "STOP: $b identifier is not $want"; exit 1; }
  codesign --verify "$f" || { echo "STOP: $b fails codesign --verify"; exit 1; }
  echo "signed $b: $(codesign -dv "$f" 2>&1 | grep -E '^(Identifier|Signature|CDHash)=' | tr '\n' ' ')"
done
cmp -s "$W/s9/swarmhud-s8/bin/swarmhud-s8-net" "$W/swarmhud-s10/bin/swarmhud-s8-net" || { echo "STOP: swarmhud-s8-net not byte-identical to S9"; exit 1; }
cat > "$W/swarmhud-s10/README.txt" <<'TXT'
SwarmHUD S10 payload (AlphaPro, AirHub, AirClient; installed by tools/fleet/swarmhud-fleet-s10.zsh upgrade)
bin/swarmhud          S10 swarmhud: the HUD is unchanged; adds 'swarmhud fleet status|fit|logs|drain|start|stop|...'
bin/swarmhud-s10-net  S10 node: advisory model fit + remote management (read-only by default)
bin/swarmhud-s8-net   byte-identical to the S9 node binary (not reinstalled; the S9 firewall rule stays valid)
Signing: S10 binaries ad-hoc codesigned com.davidrush.swarmhud.s10.node; S9 swarmhud-s8-net stays com.davidrush.swarmhud.node. Checksums: SHA256SUMS.
TXT
(cd "$W/swarmhud-s10" && shasum -a 256 bin/swarmhud bin/swarmhud-s10-net bin/swarmhud-s8-net > SHA256SUMS)
find "$W/swarmhud-s10" -exec touch -h -t 202612170000 {} +
chmod 755 "$W/swarmhud-s10" "$W/swarmhud-s10/bin" "$W/swarmhud-s10/bin/"*; chmod 644 "$W/swarmhud-s10/SHA256SUMS" "$W/swarmhud-s10/README.txt"
COPYFILE_DISABLE=1 tar --no-xattrs --no-acls --no-mac-metadata --uid 0 --gid 0 --uname root --gname wheel -czf "$OUT.tmp" -C "$W" swarmhud-s10
mv "$OUT.tmp" "$OUT"
tar -tzvf "$OUT"
cat "$W/swarmhud-s10/SHA256SUMS"
echo "S10_PAYLOAD=$OUT sha256=$(shasum -a 256 "$OUT" | cut -d' ' -f1) bytes=$(stat -f %z "$OUT")"
