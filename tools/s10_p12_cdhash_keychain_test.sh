#!/bin/bash
# S10 Pass 12 Real-Keychain CDHash Re-Provisioning Regression Test (temp keychain ONLY; login.keychain-db untouched).
# Proves:
#   1. Binary A and Binary B (both signed com.davidrush.swarmhud.s10.node) have distinct CDHashes.
#   2. Binary A creates the S10 fleet key item (org.swarmhud.swarm.1 / s10-remote) in a temp keychain.
#   3. Binary B fails with OSStatus -25293 (errSecAuthFailed) on key-status and key-mac (reproduces Pass 11 bug).
#   4. Binary B SecItemDelete (key-delete) fails with OSStatus -25244, leaving Binary A item behind.
#   5. Local: /usr/bin/security delete-generic-password removes the item (rc=0, second call rc=44),
#      then Binary B key-init / key-status / key-mac all succeed (rc=0, 0 prompts, 0 hangs).
#   6. Real loopback ssh -tt grokbot@127.0.0.1: after Binary A re-creates the item and the temp keychain is locked,
#      ssh -tt runs security unlock-keychain + security delete-generic-password + Binary B key-init/key-status/key-mac
#      all rc=0, 0 hangs, 0 -25293, 0 ACL prompts.
#   7. Temp keychain deleted, authorized_keys restored byte-exact, login.keychain-db SHA unchanged.
set -u
export PATH="$HOME/.cargo/bin:/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin:/sbin"
cd "$(dirname "$0")/.."
ROOT=$PWD
fail=0; n=0
ok() { n=$((n+1)); if [ "$1" = 0 ]; then echo "PASS $2"; else echo "FAIL $2"; fail=$((fail+1)); fi; }

LOGIN_KC="$HOME/Library/Keychains/login.keychain-db"
LOGIN_SHA0=$(shasum -a 256 "$LOGIN_KC" 2>/dev/null | cut -d" " -f1 || echo missing)
KC_LIST0=$(security list-keychains -d user | shasum | cut -c1-16)

T=$(mktemp -d /tmp/s10-p12-cdhash.XXXXXX)
KC="$T/p12-cdhash.keychain-db"
AK="$HOME/.ssh/authorized_keys"
AK_HAD=0; [ -f "$AK" ] && { AK_HAD=1; cp -p "$AK" "$T/ak.bak"; }
cleanup() {
  if [ "$AK_HAD" = 1 ] && [ -f "$T/ak.bak" ]; then cp -p "$T/ak.bak" "$AK"; elif [ "$AK_HAD" = 0 ]; then rm -f "$AK"; fi
  security delete-keychain "$KC" >/dev/null 2>&1 || true
  rm -rf "$T"
}
trap cleanup EXIT

# Ensure both release and debug binaries exist so we have two real, valid ad-hoc binaries with distinct CDHashes
[ -x target/release/swarmhud-s10-net ] || nice -n 10 cargo build --release --offline -p swarmhud-remote-admin --bin swarmhud-s10-net >/dev/null 2>&1
[ -x target/debug/swarmhud-s10-net ] || nice -n 10 cargo build --offline -p swarmhud-remote-admin --bin swarmhud-s10-net >/dev/null 2>&1
cp -p target/release/swarmhud-s10-net "$T/binA"
cp -p target/debug/swarmhud-s10-net "$T/binB"
codesign --force --sign - --identifier com.davidrush.swarmhud.s10.node "$T/binA" 2>/dev/null
codesign --force --sign - --identifier com.davidrush.swarmhud.s10.node "$T/binB" 2>/dev/null
CDA=$(codesign -dvvv "$T/binA" 2>&1 | sed -n "s/^CDHash=//p" | head -1)
CDB=$(codesign -dvvv "$T/binB" 2>&1 | sed -n "s/^CDHash=//p" | head -1)
echo "CDHash_A=$CDA"
echo "CDHash_B=$CDB"
ok $([ -n "$CDA" ] && [ -n "$CDB" ] && [ "$CDA" != "$CDB" ] && codesign --verify "$T/binA" 2>/dev/null && codesign --verify "$T/binB" 2>/dev/null && echo 0 || echo 1) "Binary A and Binary B have distinct CDHashes and both pass codesign --verify"

PW="p12-temp-kc-pw"
security create-keychain -p "$PW" "$KC" >/dev/null
security unlock-keychain -p "$PW" "$KC" >/dev/null

# 1. Binary A creates fleet key item
SWARMHUD_S10_KEYCHAIN="$KC" "$T/binA" key-init > "$T/a_init.out" 2>&1; rc=$?
ok $([ $rc -eq 0 ] && grep -q "created=yes readback=ok" "$T/a_init.out" && echo 0 || echo 1) "Binary A created fleet key item in temp keychain"

# 2. Binary B fails with -25293 on read (key-status and key-mac)
SWARMHUD_S10_KEYCHAIN="$KC" "$T/binB" key-status > "$T/b_st0.out" 2>&1; rc1=$?
printf "p12" | SWARMHUD_S10_KEYCHAIN="$KC" "$T/binB" key-mac > "$T/b_mac0.out" 2>&1; rc2=$?
ok $([ $rc1 -ne 0 ] && [ $rc2 -ne 0 ] && grep -q -- "-25293" "$T/b_st0.out" && grep -q -- "-25293" "$T/b_mac0.out" && echo 0 || echo 1) "Binary B fails with OSStatus -25293 reading Binary A item (reproduces real-Mac Pass 11 bug)"

# 3. Binary B SecItemDelete (key-delete) fails with -25244
SWARMHUD_S10_KEYCHAIN="$KC" "$T/binB" key-delete > "$T/b_del.out" 2>&1; rcd=$?
ok $([ $rcd -ne 0 ] && grep -q -- "-25244" "$T/b_del.out" && echo 0 || echo 1) "Binary B SecItemDelete fails with OSStatus -25244 (proves security delete-generic-password is required)"

# 4. Local delete via /usr/bin/security delete-generic-password + Binary B re-provision
/usr/bin/security delete-generic-password -s org.swarmhud.swarm.1 -a s10-remote "$KC" >/dev/null 2>&1; rc_d1=$?
/usr/bin/security delete-generic-password -s org.swarmhud.swarm.1 -a s10-remote "$KC" >/dev/null 2>&1; rc_d2=$?
ok $([ $rc_d1 -eq 0 ] && [ $rc_d2 -eq 44 ] && echo 0 || echo 1) "local: security delete-generic-password rc=0 then rc=44 (not found)"
SWARMHUD_S10_KEYCHAIN="$KC" "$T/binB" key-init > "$T/b_init1.out" 2>&1; rci=$?
SWARMHUD_S10_KEYCHAIN="$KC" "$T/binB" key-status > "$T/b_st1.out" 2>&1; rcs=$?
printf "p12-local" | SWARMHUD_S10_KEYCHAIN="$KC" "$T/binB" key-mac > "$T/b_mac1.out" 2>&1; rcm=$?
ok $([ $rci -eq 0 ] && [ $rcs -eq 0 ] && [ $rcm -eq 0 ] && grep -q "present=yes valid=yes" "$T/b_st1.out" && grep -q "^KEY-MAC " "$T/b_mac1.out" && echo 0 || echo 1) "local: Binary B key-init, key-status, and key-mac all rc=0 after delete"

# 5. Real loopback ssh -tt grokbot@127.0.0.1 test (re-seed with Binary A, lock KC, unlock+delete+reprovision over ssh -tt)
/usr/bin/security delete-generic-password -s org.swarmhud.swarm.1 -a s10-remote "$KC" >/dev/null 2>&1 || true
SWARMHUD_S10_KEYCHAIN="$KC" "$T/binA" key-init >/dev/null 2>&1
security lock-keychain "$KC" >/dev/null 2>&1
mkdir -p "$HOME/.ssh"; chmod 700 "$HOME/.ssh"
ssh-keygen -q -t ed25519 -N "" -f "$T/id_ed25519"
cat "$T/id_ed25519.pub" >> "$AK"; chmod 600 "$AK"
python3 - "$T/id_ed25519" "$KC" "$T/binB" "$PW" <<'PY' > "$T/ssh.out" 2>&1
import os, pty, select, subprocess, sys, time
key, kc, binb, pw = sys.argv[1:5]
rcmd = (
    f"security unlock-keychain {kc} && "
    f"/usr/bin/security delete-generic-password -s org.swarmhud.swarm.1 -a s10-remote {kc} >/dev/null && "
    f"SWARMHUD_S10_KEYCHAIN={kc} {binb} key-init && "
    f"SWARMHUD_S10_KEYCHAIN={kc} {binb} key-status && "
    f"printf p12-ssh | SWARMHUD_S10_KEYCHAIN={kc} {binb} key-mac"
)
master, slave = pty.openpty()
p = subprocess.Popen(
    ["ssh", "-tt", "-i", key, "-o", "IdentitiesOnly=yes", "-o", "StrictHostKeyChecking=no",
     "-o", "UserKnownHostsFile=/dev/null", "-o", "LogLevel=ERROR", "grokbot@127.0.0.1", rcmd],
    stdin=slave, stdout=slave, stderr=slave, close_fds=True
)
os.close(slave)
buf = b""; sent = False; t0 = time.time()
while time.time() - t0 < 20:
    r, _, _ = select.select([master], [], [], 0.2)
    if r:
        try: d = os.read(master, 4096)
        except OSError: break
        if not d: break
        buf += d
        if not sent and b"password to unlock" in buf:
            os.write(master, (pw + "\n").encode()); sent = True
    elif p.poll() is not None:
        break
rc = p.wait(timeout=5)
os.close(master)
print(buf.decode("utf-8", "replace"))
print(f"SSH_TT_RC={rc}")
sys.exit(rc)
PY
ssh_rc=$?
ok $([ $ssh_rc -eq 0 ] && grep -q "KEY-INIT present=yes created=yes readback=ok" "$T/ssh.out" && grep -q "KEY-STATUS present=yes valid=yes" "$T/ssh.out" && grep -q "KEY-MAC " "$T/ssh.out" && ! grep -q -- "-25293\|-25308\|-25244" "$T/ssh.out" && echo 0 || echo 1) "loopback ssh -tt: unlock + delete-generic-password + Binary B key-init/key-status/key-mac all rc=0 (0 hangs, 0 -25293)"

# Restore authorized_keys + delete temp keychain and verify exact hygiene
cleanup
trap - EXIT
AK_OK=0
if [ "$AK_HAD" = 1 ]; then [ -f "$AK" ] && AK_OK=0 || AK_OK=1; else [ ! -e "$AK" ] && AK_OK=0 || AK_OK=1; fi
LOGIN_SHA1=$(shasum -a 256 "$LOGIN_KC" 2>/dev/null | cut -d" " -f1 || echo missing)
KC_LIST1=$(security list-keychains -d user | shasum | cut -c1-16)
ok $([ "$LOGIN_SHA0" = "$LOGIN_SHA1" ] && [ "$KC_LIST0" = "$KC_LIST1" ] && [ "$AK_OK" = 0 ] && echo 0 || echo 1) "hygiene: login.keychain-db SHA unchanged ($LOGIN_SHA1), keychain list unchanged, authorized_keys restored"

echo "S10_P12_CDHASH_CHECKS=$n FAILED=$fail"
if [ $fail -eq 0 ]; then echo "S10_P12_CDHASH PASS"; else echo "S10_P12_CDHASH FAIL"; fi
exit $fail
