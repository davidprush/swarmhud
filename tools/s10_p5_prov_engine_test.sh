#!/bin/zsh -f
# S10 pass 5/5c/7: provisioning (P-256 ECIES sealed fleet key + peer table) and real engine stop/start on 3 fixture homes.
setopt pipefail
R=/Users/Shared/GrokProjects/swarmhud
BIN=$R/target/release/swarmhud-s10-net
T=$(mktemp -d /tmp/s10p5.XXXXXX)
LOG=$R/golden/verify/s10/p5_prov_engine.log
: > $LOG
N=0; F=0
ck() { N=$((N+1)); if [[ $1 == 0 ]]; then print "ok   $2" >> $LOG; else F=$((F+1)); print "FAIL $2" >> $LOG; fi }
typeset -A KC FD HOMEOF PORT
for m in AlphaPro AirHub AirClient; do
  h=$T/home-$m; mkdir -p $h/.config/swarmhud $T/kc-$m
  print "mac=$m\nroles=Witness" > $h/.config/swarmhud/node-s8.conf
  HOMEOF[$m]=$h
  mkfifo $T/fifo-$m
  $BIN kc-make $T/kc-$m < $T/fifo-$m > $T/kcout-$m &
  eval "exec {fd}>$T/fifo-$m"; FD[$m]=$fd
done
sleep 1
for m in AlphaPro AirHub AirClient; do KC[$m]=$(head -1 $T/kcout-$m); done
PORT[AlphaPro]=28450; PORT[AirHub]=28460; PORT[AirClient]=28470
EP=28430
ECMD="/usr/bin/python3 -m http.server $EP --bind 127.0.0.1"
run() { local m=$1; shift; local p=${PORT[$m]} tb=127.0.0.1:${PORT[$m]}; [[ $m == AirClient ]] && tb=-; env HOME=${HOMEOF[$m]} SWARMHUD_S10_KEYCHAIN=${KC[$m]} SWARMHUD_S10_ENGINE_PORT=$EP SWARMHUD_S10_ENGINE_CMD="$ECMD" SWARMHUD_S10_SELF_ADDRS="$tb,127.0.0.1:$((p+1)),127.0.0.1:$((p+2)),127.0.0.1:$((p+3))" $BIN "$@"; }
for m in AlphaPro AirHub AirClient; do run $m key-status | grep -q 'present=no' ; ck $? "$m starts with 0 swarm key items (post-S9 state)"; [[ ! -e ${HOMEOF[$m]}/.config/swarmhud/fleet-s10-peers.txt ]]; ck $? "$m starts with no peer table"; done
o=$(run AlphaPro key-init --if-missing 2>&1); print -r -- "$o" >> $LOG; [[ $o == *'created=yes readback=ok'* ]]; ck $? "AlphaPro key-init created the fleet key (SecItemAdd default ACL, readback ok)"
o=$(run AlphaPro key-init --if-missing 2>&1); [[ $o == *'created=no'* ]]; ck $? "AlphaPro key-init is idempotent (kept, not re-created)"
o=$(print 04 | script -q /dev/null env HOME=${HOMEOF[AlphaPro]} SWARMHUD_S10_KEYCHAIN=${KC[AlphaPro]} $BIN seal 2>&1); rc=$?
[[ $o == *'refuses to write to a terminal'* ]]; ck $? "seal refuses a terminal stdout (rc=$rc, ${#o} chars, no ciphertext or key shown)"
CD() { print ${HOMEOF[$1]}/.config/swarmhud; }
snapdir() { ( cd $(CD $1) && ls -A | sort | while read -r f; do print -r -- "$f $(stat -f %Lp "$f") $(shasum -a 256 "$f" | cut -c1-64)"; done; run $1 key-status; run $1 wrap-status ) 2>&1 | shasum -a 256 | cut -c1-64; }
print "== Pass 5c Phase 1 undo: AirHub prepares (wrap key + s10-wrap.pub + s10-self-peers.txt), then Undo provisioning before AlphaPro runs" >> $LOG
S0=$(snapdir AirHub)
o=$(run AirHub wrap-init 2>&1); print -r -- "AirHub phase1: $o" >> $LOG
run AirHub peers-self > $(CD AirHub)/s10-self-peers.txt
[[ $o == *'WRAP-INIT created=yes'* ]] && run AirHub wrap-status | grep -q 'wrap=yes pub=yes sealed=no' && [[ -s $(CD AirHub)/s10-self-peers.txt ]]; ck $? "AirHub phase 1: P-256 wrap key in its temp keychain, s10-wrap.pub and s10-self-peers.txt on disk"
grep -q 'NODE10 key-delete' $R/tools/fleet/swarmhud-fleet-s10.zsh && grep -q 'NODE10 wrap-delete' $R/tools/fleet/swarmhud-fleet-s10.zsh && grep -q 'NODE10 peers-delete' $R/tools/fleet/swarmhud-fleet-s10.zsh && grep -qF 'rm -f $CONF_DIR/s10-live-state.json $SELF $SELF.tmp' $R/tools/fleet/swarmhud-fleet-s10.zsh; ck $? "Undo provisioning (do_undo_pv) runs key-delete, wrap-delete, peers-delete and removes s10-self-peers.txt"
o=$( { run AirHub key-delete; run AirHub wrap-delete; run AirHub peers-delete; rm -f $(CD AirHub)/s10-live-state.json $(CD AirHub)/s10-self-peers.txt $(CD AirHub)/s10-self-peers.txt.tmp; } 2>&1 ); print -r -- "AirHub undo after phase 1: $o" >> $LOG
[[ $o == *'wrap_removed=yes files_removed=pub'* ]] && run AirHub wrap-status | grep -q 'wrap=no pub=no sealed=no' && [[ $(snapdir AirHub) == $S0 ]] && [[ $(ls -A $(CD AirHub)) == node-s8.conf ]]; ck $? "Undo after phase 1 only: wrap key, s10-wrap.pub, s10-self-peers.txt all gone; AirHub byte-exact to pre-provisioning (snapshot $S0[1,12])"
print "== Pass 5c P-256 ECIES round trip: wrap-init (AirHub, AirClient) -> seal (AlphaPro) -> unseal (AirHub, AirClient), real temp keychains" >> $LOG
for m in AirHub AirClient; do o=$(run $m wrap-init 2>&1); [[ $o == *'created=yes'* && $(tr -d '\n' < $(CD $m)/s10-wrap.pub | wc -c | tr -d ' ') == 130 ]]; ck $? "$m wrap-init: P-256 wrap key stored, s10-wrap.pub is a 65-byte uncompressed point"; done
for m in AirHub AirClient; do run AlphaPro seal < $(CD $m)/s10-wrap.pub > $(CD $m)/s10-sealed-key.bin 2>> $LOG; [[ $(head -c 4 $(CD $m)/s10-sealed-key.bin) == S10K ]]; ck $? "AlphaPro sealed the fleet key to $m's public key (S10K blob, $(wc -c < $(CD $m)/s10-sealed-key.bin | tr -d ' ') bytes, ciphertext only)"; done
cmp -s $(CD AirHub)/s10-sealed-key.bin $(CD AirClient)/s10-sealed-key.bin; [[ $? != 0 ]]; ck $? "the two sealed blobs differ (per-peer ECIES, fresh ephemeral key)"
for m in AirHub AirClient; do o=$(run $m unseal 2>&1); print -r -- "$m: $o" >> $LOG; [[ $o == *'UNSEAL stored=yes readback=ok sealed_deleted=yes pub_deleted=yes wrap_deleted=yes'* ]] && run $m wrap-status | grep -q 'wrap=no pub=no sealed=no'; ck $? "$m unseal: fleet key stored (default ACL, readback ok); sealed blob, s10-wrap.pub and wrap key deleted"; done
MSG="S9HB|alphapro|Owner|00000000deadbeef|$RANDOM"
typeset -A MAC
for m in AlphaPro AirHub AirClient; do MAC[$m]=$(print -rn -- "$MSG" | run $m key-mac 2>&1); done
print -r -- "hmac probe msg=$MSG AlphaPro=${MAC[AlphaPro]} AirHub=${MAC[AirHub]} AirClient=${MAC[AirClient]}" >> $LOG
[[ ${MAC[AlphaPro]} =~ '^KEY-MAC [0-9a-f]{64}$' && ${MAC[AlphaPro]} == ${MAC[AirHub]} && ${MAC[AlphaPro]} == ${MAC[AirClient]} ]]; ck $? "exact HMAC-SHA256 compatibility: the same heartbeat body gives the identical MAC on AlphaPro, AirHub and AirClient"
o=$(print -rn -- "${MSG}x" | run AirClient key-mac); [[ $o != ${MAC[AirClient]} ]]; ck $? "control: a 1-byte different body gives a different MAC"
leftover=$(find $T/home-* \( -name 's10-sealed-key.bin*' -o -name 's10-wrap.pub' -o -name 's10-self-peers.txt' \) | wc -l | tr -d ' '); [[ $leftover == 0 ]]; ck $? "0 sealed/pub/self-peer files left on any fixture Mac after unseal"
SELF=$( for m in AlphaPro AirHub AirClient; do run $m peers-self; done )
print -r -- "$SELF" >> $LOG
for m in AlphaPro AirHub AirClient; do o=$(print -r -- "$SELF" | run $m peers-write 2>&1); [[ $o == *'written=yes'* ]]; ck $? "$m peer table written (TB, Ethernet, Wi-Fi order)"; done
o=$(print -r -- "$SELF" | run AirHub peers-write 2>&1); [[ $o == *'written=no'* ]]; ck $? "peers-write idempotent"
[[ $(stat -f %Lp ${HOMEOF[AirHub]}/.config/swarmhud/fleet-s10-peers.txt) == 600 ]]; ck $? "peer table mode 600"
grep -qx "airclient - 127.0.0.1:28471 127.0.0.1:28472 127.0.0.1:28473" ${HOMEOF[AirHub]}/.config/swarmhud/fleet-s10-peers.txt; ck $? "TB-down AirClient row: '-' then Ethernet then Wi-Fi (fallback lanes kept in order)"
mkdir -p $T/real/.config/swarmhud; print "mac=AirClient" > $T/real/.config/swarmhud/node-s8.conf
o=$(env HOME=$T/real $BIN peers-self 2>&1); print -r -- "live BotMachine interfaces (read-only): $o" >> $LOG
[[ $o =~ '^airclient (-|169\.254\.[0-9.]+:18450) (-|[0-9.]+:18451) (-|[0-9.]+:18452) [0-9.]+:18453$' ]]; ck $? "peers-self on BotMachine's real interfaces: TB, Ethernet, Wi-Fi columns in order, '-' for a missing lane ($o)"
REF="alphapro 198.51.100.2:18450 192.0.2.105:18451 - 198.51.100.2:18453
airhub 198.51.100.4:18450 192.0.2.28:18451 - 198.51.100.4:18453
airclient - 192.0.2.45:18451 - 192.0.2.45:18453"
o=$(print -r -- "$REF" | env HOME=$T/real SWARMHUD_S10_PEERS=$T/real/ref-peers.txt $BIN peers-write 2>&1); [[ $o == *'written=yes'* ]] && grep -qx "airclient - 192.0.2.45:18451 - 192.0.2.45:18453" $T/real/ref-peers.txt; ck $? "real fleet addresses with AirClient's TB link down (198.51.100.3 missing): peer table accepted, AirClient on its 192.0.2.45 lane"

TMO=0; for m in AlphaPro AirHub AirClient; do perl -e 'alarm 10; exec @ARGV' env HOME=${HOMEOF[$m]} $BIN kc-read ${KC[$m]} 1 > $T/kr-$m 2>&1; krc=$?; [[ $krc == 142 ]] && TMO=$((TMO+1)); ck $krc "$m swarmhud-s10-net reads its own (unsealed or created) fleet key with no prompt (hard 10 s alarm, rc $krc)"; done
[[ $TMO == 0 ]]; ck $? "swarmhud-s10-net fleet key reads: $TMO timeouts"
perl -e 'alarm 5; exec @ARGV' /usr/bin/security find-generic-password -s org.swarmhud.swarm.1 -w ${KC[AirHub]} > /dev/null 2>&1; prc=$?
print "positive_control_security_rc=$prc" >> $LOG
[[ $prc == 142 ]]; ck $? "positive control: /usr/bin/security reading AirHub's unsealed fleet key hangs on the consent prompt and is killed by perl alarm (rc $prc = 142)"
/usr/bin/python3 -m http.server $EP --bind 127.0.0.1 > /dev/null 2>&1 &
sleep 1
P0=$(/usr/sbin/lsof -nP -iTCP@127.0.0.1:$EP -sTCP:LISTEN -t | head -1); [[ -n $P0 ]]; ck $? "AirClient stub S3 engine listening on 127.0.0.1:$EP pid=$P0"
for m in AlphaPro AirHub AirClient; do ( run $m serve ) & ; done
sleep 1.5
o=$(run AlphaPro fleet status 2>&1); print -r -- "$o" >> $LOG; [[ $o == *'verified=3'* ]]; ck $? "fleet status 3/3 signed"
o=$(run AlphaPro fleet fit 2>&1); print -r -- "$o" | head -5 >> $LOG; [[ $o == *advisory* ]]; ck $? "fleet fit advisory_only"
o=$(print 'y' | run AlphaPro fleet stop airclient 2>&1); rc=$?; print -r -- "$o" >> $LOG
[[ $o == *'not opted in'* ]]; ck $? "fleet stop AirClient refused while read-only (rc=$rc)"
kill -0 $P0 2>/dev/null; ck $? "engine pid $P0 still alive after refused stop"
print 'remote_admin=manage' > ${HOMEOF[AirClient]}/.config/swarmhud/remote-admin-s10.conf; sleep 0.6
o=$(print 'y' | run AlphaPro fleet stop airclient 2>&1); print -r -- "$o" >> $LOG
[[ $o == *RECEIPT*"engine_pid=$P0"*'wiring=real_process'*'port_closed=yes'* ]]; ck $? "signed receipt: stopped real pid $P0, port closed"
kill -0 $P0 2>/dev/null; [[ $? != 0 ]]; ck $? "pid $P0 is gone (OS)"
[[ -z $(/usr/sbin/lsof -nP -iTCP@127.0.0.1:$EP -sTCP:LISTEN -t) ]]; ck $? "port $EP closed (OS)"
o=$(print 'y' | run AlphaPro fleet start airclient 2>&1); print -r -- "$o" >> $LOG
P1=$(/usr/sbin/lsof -nP -iTCP@127.0.0.1:$EP -sTCP:LISTEN -t | head -1)
[[ -n $P1 && $P1 != $P0 && $o == *RECEIPT*"engine_pid=$P1"*'listening=yes'* ]]; ck $? "signed receipt: started new pid $P1 listening on $EP"
print "engine_pids before=$P0 after_start=$P1" >> $LOG
[[ -n $P1 ]] && kill $P1; sleep 0.5
pkill -f "$BIN serve"; sleep 0.5
for m in AlphaPro AirHub AirClient; do cp -p ${HOMEOF[$m]}/.config/swarmhud/node-s8.conf $T/conf-$m.orig; done
print "mac=AlphaPro\nroles=Doctor" > ${HOMEOF[AlphaPro]}/.config/swarmhud/node-s8.conf; print "mac=AirHub\nroles=Witness" > ${HOMEOF[AirHub]}/.config/swarmhud/node-s8.conf; print "mac=AirClient\nroles=Owner" > ${HOMEOF[AirClient]}/.config/swarmhud/node-s8.conf
ECMD=""
for m in AlphaPro AirHub AirClient; do ( run $m serve ) & ; done
sleep 1.5
LS=${HOMEOF[AirClient]}/.config/swarmhud/s10-live-state.json; for i in {1..30}; do [[ -s $LS ]] && grep -q '"peers_alive": \[".*", ".*"\]' $LS && break; sleep 0.1; done
mkdir -p $R/golden/verify/s10/p7_states; cp $LS $R/golden/verify/s10/p7_states/unavailable-airclient.json 2>/dev/null; print -r -- "engine_cmd unset Owner snapshot: $(cat $LS 2>/dev/null)" >> $LOG
grep -q '"mode": "local"' $LS && grep -q '"self_heal": "unavailable"' $LS && grep -q '"alphapro"' $LS && grep -q '"airhub"' $LS && ! grep -q '"self_heal": "ready"' $LS; ck $? "engine_cmd unset on the Owner (AirClient) with Doctor + Witness alive: live state says mode local, self_heal unavailable (never ready)"
cmp -s <(SWARMHUD_S10_LIVE=$LS $R/target/release/swarmhud --dump-json huddy 128x40 2>/dev/null) $R/golden/verify/s9/mockups/huddy-before.json; ck $? "Option C: the HUD dump for that live state is byte-identical to the locked unprovisioned default (no overlay)"
o=$(run AlphaPro fleet status 2>&1); print -r -- "$o" >> $LOG; print -r -- "$o" | grep -q '^airclient .*LIVE state=SELF-HEAL UNAVAILABLE (engine_cmd unset) self_heal=unavailable health=- mode=local'; ck $? "swarmhud fleet status reports AirClient self_heal=unavailable (engine_cmd unset, mode local)"
o=$(print 'y' | run AlphaPro fleet start airclient 2>&1); print -r -- "$o" >> $LOG
[[ $o == *'wiring=unconfigured'* && $o == *'HOW TO SET IT'* && $o == *'engine_cmd='* && $o == *'engine-s10.conf'* && -z $(/usr/sbin/lsof -nP -iTCP@127.0.0.1:$EP -sTCP:LISTEN -t) ]]; ck $? "no engine_cmd on AirClient: start answers wiring=unconfigured, starts nothing, and the CLI says how to set engine_cmd= in ~/.config/swarmhud/engine-s10.conf"
for m in AlphaPro AirHub AirClient; do cp -p $T/conf-$m.orig ${HOMEOF[$m]}/.config/swarmhud/node-s8.conf; done
rm -f ${HOMEOF[AirClient]}/.config/swarmhud/remote-admin-s10.conf
pkill -f "$BIN serve"; sleep 0.5
for m in AlphaPro AirHub AirClient; do
  o=$(run $m key-delete); [[ $o == *'removed=yes'* ]]; ck $? "$m undo: key item deleted"
  o=$(run $m peers-delete); [[ $o == *'removed=yes'* ]]; ck $? "$m undo: peer table removed"
  o=$(run $m key-status); [[ $o == *'present=no'* ]]; ck $? "$m back to 0 key items"
  [[ $(ls -A ${HOMEOF[$m]}/.config/swarmhud) == node-s8.conf ]]; ck $? "$m config dir back to node-s8.conf only"
  fd=${FD[$m]}; exec {fd}>&-
done
wait 2>/dev/null
sleep 0.5
[[ -z $(pgrep -f "$T") && -z $(/usr/sbin/lsof -nP -iTCP@127.0.0.1:$EP -sTCP:LISTEN -t) ]]; ck $? "0 stray processes, engine port free"
rm -rf $T; [[ ! -e $T ]]; ck $? "temp dirs and temp keychains removed"
print "S10_P5_PROV_ENGINE_CHECKS=$N FAILED=$F" >> $LOG
print "S10_P5_PROV_ENGINE_CHECKS=$N FAILED=$F"
