#!/bin/zsh -f
# S10 Pass 8c: interrupted install-engine recovery (SIGKILL partway: re-run STOP naming Undo Engine; undo-engine on the
# partial folder byte-exact; SIGTERM partway: trap cleans up), scp failing partway through a large file (clean STOP,
# nothing left), interrupted-after-manifest synthetic case, and real run-engine.sh start timing (2 starts).
# Fixture homes on BotMachine only; scp is a shim that copies from runtimes/s10-engine-bundle. Log: golden/verify/s10/p8c_engine_recovery.log
setopt pipefail
R=/Users/Shared/GrokProjects/swarmhud
FX=$R/tmp/s10p8c_fx
LOG=$R/golden/verify/s10/p8c_engine_recovery.log
S=$R/tools/fleet/swarmhud-fleet-s10.zsh
B=$R/runtimes/s10-engine-bundle
BM=$B/s10-engine-bundle.sha256
EP=28441
rm -rf $FX; mkdir -p $FX/shims; : > $LOG
N=0; F=0
ck() { N=$((N+1)); if [[ $1 == 0 ]]; then print "ok   $2" | tee -a $LOG; else F=$((F+1)); print "FAIL $2" | tee -a $LOG; fi }
print '#!/bin/sh\n[ "$1" = "-un" ] && { echo david; exit 0; }\nexec /usr/bin/id "$@"' > $FX/shims/id
print '#!/bin/sh\necho "$FIXTURE_HOST"' > $FX/shims/scutil
cat > $FX/shims/scp <<EOF
#!/bin/sh
# fixture scp: last two args are src dst; copies from the bundle (APFS clone); mode file can make it fail partway
prev=""; last=""; for a in "\$@"; do prev=\$last; last=\$a; done
src=\$prev; dst=\$last; name=\$(basename "\$src")
case "\$src" in david@botmachine.local:$B/*) ;; *) echo "scp-shim: bad source \$src" >&2; exit 9;; esac
[ "\$(stat -L -f %r /dev/stdin)" = "\$(stat -f %r /dev/null)" ] || { echo "scp-shim: stdin is not /dev/null" >&2; exit 9; }
echo "scp \$name" >> $FX/scp.log
mode=\$(cat $FX/scp.mode 2>/dev/null)
if [ "\$mode" = "fail-\$name" ]; then head -c 50000000 "$B/\$name" > "\$dst"; echo "client_loop: send disconnect: Broken pipe" >&2; echo "partial \$(stat -f %z "\$dst")" >> $FX/scp.log; exit 1; fi
if [ "\$mode" = "slow" ]; then sleep 1; fi
cp -c "$B/\$name" "\$dst"
EOF
chmod 755 $FX/shims/*
mkhome() { local h=$FX/home-$1; mkdir -p $h/.config/swarmhud $h/.local/share/swarmhud-s10 $h/.local/bin; print "stage s10\nmac $1" > $h/.local/share/swarmhud-s10/.install-manifest; print "mac=$1\nnode_id=x\nroles=Owner" > $h/.config/swarmhud/node-s8.conf; print $h; }
fx() { local m=$1; shift; ( cd $FX/home-$m && env -i HOME=$FX/home-$m USER=david LOGNAME=david TMPDIR=/tmp PATH=$FX/shims:/usr/bin:/bin:/usr/sbin:/sbin FIXTURE_HOST=$m \
  HTTP_PROXY=http://127.0.0.1:9 HTTPS_PROXY=http://127.0.0.1:9 ALL_PROXY=http://127.0.0.1:9 http_proxy=http://127.0.0.1:9 https_proxy=http://127.0.0.1:9 HF_HUB_OFFLINE=1 PIP_NO_INDEX=1 \
  SWARMHUD_S10_ENGINE_PORT=$EP nice -n 10 /bin/zsh -f $S "$@" ); }
snap() { ( cd $1 && find . -print | LC_ALL=C sort | while read -r p; do if [[ -L $p ]]; then print -r -- "L $p $(readlink $p)"; elif [[ -f $p ]]; then print -r -- "F $p $(stat -f %Lp $p) $(shasum -a 256 $p | cut -c1-64)"; else print -r -- "D $p $(stat -f %Lp $p)"; fi; done ) | shasum -a 256 | cut -c1-64; }
killfx() { pkill -9 -f "swarmhud-fleet-s10.zsh install-engine" 2>/dev/null; pkill -9 -f "$FX/home-" 2>/dev/null; sleep 0.5; }
IP="y"; UP="y"
E=$FX/home-AirClient/.local/share/swarmhud-s10-engine
print "== start $(date '+%F %T %Z')" >> $LOG
H=$(mkhome AirClient); print "engine_port=18430" > $H/.config/swarmhud/engine-s10.conf; chmod 600 $H/.config/swarmhud/engine-s10.conf; S0=$(snap $H)

print "== scp fails partway through model--model.safetensors (50 MB of 2.9 GB written, exit 1)" >> $LOG
print fail-model--model.safetensors > $FX/scp.mode; : > $FX/scp.log
o=$(print $IP | fx AirClient install-engine AirClient $BM 2>&1); rc=$?; print -r -- "$o" | tail -3 >> $LOG; cat $FX/scp.log >> $LOG
[[ $rc == 9 && $o == *'STOP: could not copy model file model.safetensors from BotMachine: nothing changed'* ]] && grep -q '^partial 50000000' $FX/scp.log; ck $? "scp exits 1 after writing 50 MB of model.safetensors: clean STOP naming the file (rc $rc)"
[[ ! -e $E && -z "$(ls -A $H/.config/swarmhud | grep -v '^node-s8.conf$' | grep -v '^engine-s10.conf$')" && $(snap $H) == $S0 ]]; ck $? "scp partial failure: partial file, dl/ and engine folder removed; engine-s10.conf untouched; home byte-exact"
print fail-s10-engine-python-3.13.18.tgz > $FX/scp.mode
o=$(print $IP | fx AirClient install-engine AirClient $BM 2>&1); rc=$?
[[ $rc == 9 && $o == *'STOP: could not copy s10-engine-python-3.13.18.tgz from BotMachine (SSH or network): nothing changed'* && ! -e $E && $(snap $H) == $S0 ]]; ck $? "scp failing on the first file: clean STOP, home byte-exact (rc $rc)"

print "== Case A/B: SIGKILL partway (while copying), then re-run / undo-engine" >> $LOG
print slow > $FX/scp.mode
( print $IP | fx AirClient install-engine AirClient $BM > $FX/kill1.out 2>&1 ) &
for i in {1..300}; do [[ -f $E/dl/s10-engine-wheels.tar ]] && break; sleep 0.1; done
killfx; wait 2>/dev/null
P1=$(snap $H)
[[ -d $E && ! -f $E/.install-manifest && $P1 != $S0 ]]; ck $? "SIGKILL while copying: partial $E left ($(du -sk $E | cut -f1) KB), no install manifest"
print "" > $FX/scp.mode
o=$(print $IP | fx AirClient install-engine AirClient $BM 2>&1); rc=$?; print -r -- "$o" >> $LOG
[[ $rc == 3 && $o == *'STOP: '*'is not a complete S10 engine install (an earlier install was interrupted). Run undo-engine on AirClient first'*'nothing changed'* && $o != *'Proceed? [y/n]'* && $(snap $H) == $P1 ]]; ck $? "Case A: re-run STOPs before the phrase with a plain message naming Undo Engine and its phrase; partial folder left exactly as it was (rc $rc)"
o=$(print $UP | fx AirClient undo-engine AirClient 2>&1); rc=$?; print -r -- "$o" >> $LOG
[[ $rc == 0 && $o == *'interrupted install: no completion record'* && ! -e $E && $(snap $H) == $S0 ]]; ck $? "Case B: undo-engine on the partial folder (no manifest, no conf backup) -> home byte-exact to pre-install (rc $rc)"

print "== SIGKILL later (while unpacking/installing wheels) then undo-engine" >> $LOG
( print $IP | fx AirClient install-engine AirClient $BM > $FX/kill2.out 2>&1 ) &
for i in {1..600}; do [[ -d $E/venv ]] && break; sleep 0.1; done
killfx; wait 2>/dev/null
[[ -d $E/python && ! -f $E/.install-manifest ]]; ck $? "SIGKILL during venv/wheel install: partial folder with python/ left"
o=$(print $UP | fx AirClient undo-engine AirClient 2>&1); rc=$?
[[ $rc == 0 && ! -e $E && $(snap $H) == $S0 ]]; ck $? "undo-engine after the later kill -> byte-exact (rc $rc)"

print "== synthetic: killed after the manifest 'prior' line and after engine-s10.conf was replaced, before 'conf'/'complete'" >> $LOG
mkdir -p $E; cp -p $H/.config/swarmhud/engine-s10.conf $E/backup-engine-s10.conf
print "stage s10-engine\nmac AirClient\nprior present $(shasum -a 256 $H/.config/swarmhud/engine-s10.conf | cut -c1-64)\nmodel x y" > $E/.install-manifest
print "engine_port=18430\nengine_cmd=$E/run-engine.sh" > $H/.config/swarmhud/engine-s10.conf; print junk > $H/.config/swarmhud/.engine-s10.AbC123
o=$(print $UP | fx AirClient undo-engine AirClient 2>&1); rc=$?; print -r -- "$o" >> $LOG
[[ $rc == 0 && $(snap $H) == $S0 ]]; ck $? "interrupted after conf swap: undo-engine restores engine-s10.conf from the backup byte-exact and removes the temp conf (rc $rc)"

print "== SIGTERM partway: the trap cleans up" >> $LOG
print slow > $FX/scp.mode
( print $IP | fx AirClient install-engine AirClient $BM > $FX/term.out 2>&1 ) &
for i in {1..300}; do [[ -f $E/dl/s10-engine-wheels.tar ]] && break; sleep 0.1; done
pkill -TERM -f "zsh -f $S install-engine"; for i in {1..100}; do pgrep -f "swarmhud-fleet-s10.zsh install-engine" > /dev/null || break; sleep 0.1; done; wait 2>/dev/null
cat $FX/term.out | tail -2 >> $LOG
[[ $(cat $FX/term.out) == *'STOP: interrupted: nothing changed'* && ! -e $E && $(snap $H) == $S0 ]]; ck $? "SIGTERM while copying: trap -> STOP: interrupted, nothing changed; home byte-exact"

print "== full install through the scp shim, then real run-engine.sh timing (2 starts)" >> $LOG
print "" > $FX/scp.mode; : > $FX/scp.log; T0=$(date +%s)
o=$(print $IP | fx AirClient install-engine AirClient $BM 2>&1); rc=$?; print -r -- "$o" | tail -4 >> $LOG
print "install_seconds=$(( $(date +%s) - T0 )) scp_calls=$(wc -l < $FX/scp.log | tr -d ' ')" >> $LOG
[[ $rc == 0 && $o == *'all 12 verified'* && $(cat $H/.config/swarmhud/engine-s10.conf) == *"engine_cmd=$E/run-engine.sh"* ]]; ck $? "clean install through the scp path (15 scp calls, all sha-verified), engine_cmd set (rc $rc)"
for k in 1 2; do
  t0=$(perl -MTime::HiRes=time -e 'printf "%d", time*1000'); $E/run-engine.sh > $FX/eng$k.log 2>&1 &
  ep=$!; up=""; for i in {1..600}; do /usr/sbin/lsof -nP -iTCP@127.0.0.1:$EP -sTCP:LISTEN -t > /dev/null 2>&1 && { up=yes; break; }; sleep 0.05; done
  t1=$(perl -MTime::HiRes=time -e 'printf "%d", time*1000'); print "engine_start_$k listen_ms=$((t1-t0)) up=$up" | tee -a $LOG
  kill -TERM $ep 2>/dev/null; for i in {1..100}; do kill -0 $ep 2>/dev/null || break; sleep 0.1; done; kill -9 $ep 2>/dev/null
  [[ $up == yes ]]; ck $? "real mlx_lm.server via run-engine.sh start $k binds 127.0.0.1:$EP ($((t1-t0)) ms)"
done
o=$(print $UP | fx AirClient undo-engine AirClient 2>&1); rc=$?
[[ $rc == 0 && $(snap $H) == $S0 ]]; ck $? "undo-engine after the full install: byte-exact (engine-s10.conf restored, mode 600)"
LEFT=$(( $(pgrep -f "$FX/" | wc -l) + $(/usr/sbin/lsof -nP -iTCP@127.0.0.1:$EP -sTCP:LISTEN -t | wc -l) ))
[[ $LEFT == 0 ]]; ck $? "0 stray processes / listeners ($LEFT)"
rm -rf $FX
print "S10_P8C_RECOVERY_CHECKS=$N FAILED=$F" | tee -a $LOG
exit $F
