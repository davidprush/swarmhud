#!/bin/zsh -f
# S10 Pass 8b: offline S3 engine install / undo fixtures on homes that mirror the real Macs (no python3.13, no uv,
# proxies pointed at a closed port, HF_HUB_OFFLINE=1, PIP_NO_INDEX=1). Log: golden/verify/s10/p8b_engine_install_test.log
setopt pipefail
R=/Users/Shared/GrokProjects/swarmhud
FX=$R/tmp/s10p8b_fx
LOG=$R/golden/verify/s10/p8b_engine_install_test.log
S=$R/tools/fleet/swarmhud-fleet-s10.zsh
B=$R/runtimes/s10-engine-bundle
BM=$B/s10-engine-bundle.sha256
SNAPID=32f3e8ecf65426fc3306969496342d504bfa13f3
EP=28431
rm -rf $FX; mkdir -p $FX/shims; : > $LOG
N=0; F=0
ck() { N=$((N+1)); if [[ $1 == 0 ]]; then print "ok   $2" | tee -a $LOG; else F=$((F+1)); print "FAIL $2" | tee -a $LOG; fi }
print '#!/bin/sh\n[ "$1" = "-un" ] && { echo david; exit 0; }\nexec /usr/bin/id "$@"' > $FX/shims/id
print '#!/bin/sh\necho "$FIXTURE_HOST"' > $FX/shims/scutil
chmod 755 $FX/shims/*
mkhome() { local h=$FX/home-$1; mkdir -p $h/.config/swarmhud $h/.local/share/swarmhud-s10 $h/.local/bin; print "stage s10\nmac $1" > $h/.local/share/swarmhud-s10/.install-manifest; print "mac=$1\nnode_id=x\nroles=Owner" > $h/.config/swarmhud/node-s8.conf; print $h; }
fx() { local m=$1; shift; ( cd $FX/home-$m && env -i HOME=$FX/home-$m USER=david LOGNAME=david TMPDIR=/tmp PATH=$FX/shims:/usr/bin:/bin:/usr/sbin:/sbin FIXTURE_HOST=$m \
  HTTP_PROXY=http://127.0.0.1:9 HTTPS_PROXY=http://127.0.0.1:9 ALL_PROXY=http://127.0.0.1:9 http_proxy=http://127.0.0.1:9 https_proxy=http://127.0.0.1:9 HF_HUB_OFFLINE=1 PIP_NO_INDEX=1 \
  SWARMHUD_S10_ENGINE_SRC=$SRC SWARMHUD_S10_FREE_KB=$FREE SWARMHUD_S10_ENGINE_PORT=$EP nice -n 10 /bin/zsh -f $S "$@" ); }
snap() { ( cd $1 && find . -print | LC_ALL=C sort | while read -r p; do if [[ -L $p ]]; then print -r -- "L $p $(readlink $p)"; elif [[ -f $p ]]; then print -r -- "F $p $(stat -f %Lp $p) $(shasum -a 256 $p | cut -c1-64)"; else print -r -- "D $p $(stat -f %Lp $p)"; fi; done ) | shasum -a 256 | cut -c1-64; }
print "== start $(date '+%F %T %Z')" >> $LOG

o=$(env -i PATH=$FX/shims:/usr/bin:/bin:/usr/sbin:/sbin /bin/zsh -fc 'command -v uv; command -v python3.13; command -v python3.12; command -v brew; true'); print -r -- "fixture PATH finds: [$o]" >> $LOG
[[ -z $o ]]; ck $? "fixture PATH (shims:/usr/bin:/bin:/usr/sbin:/sbin) has no uv, no python3.13, no python3.12, no brew"
o=$(env -i HTTPS_PROXY=http://127.0.0.1:9 /usr/bin/curl -sS -m 5 https://pypi.org/simple/ 2>&1); [[ $? != 0 ]]; ck $? "network probe through the fixture proxy fails (PyPI unreachable in fixtures)"

SRC=$B; FREE=""
H1=$(mkhome AirClient); S0=$(snap $H1)
FREE=10485759
o=$(print "y" | fx AirClient install-engine AirClient $BM 2>&1); rc=$?; print -r -- "$o" >> $LOG
[[ $rc != 0 && $o == *'size:    download about 3.0 GB'* && $o == *'free:    9 GB free'* && $o == *'STOP: only 9 GB free'*'nothing changed'* && $o != *'Proceed? [y/n]'* ]]; ck $? "free disk 10485759 KB (< 10 GB): size and free shown, clean STOP before the typed phrase (rc $rc)"
[[ ! -e $H1/.local/share/swarmhud-s10-engine && $(snap $H1) == $S0 ]]; ck $? "< 10 GB STOP: 0 files created, home byte-exact"
FREE=10485760
o=$(print "WRONG" | fx AirClient install-engine AirClient $BM 2>&1); rc=$?
[[ $rc != 0 && $o == *'declined: nothing changed'* && $(snap $H1) == $S0 ]]; ck $? "exactly 10 GB free passes the check; a wrong phrase changes nothing"

mkdir -p $FX/badsrc; for f in $B/*; do cp -c $f $FX/badsrc/; done; printf 'x' >> $FX/badsrc/s10-engine-wheels.tar
SRC=$FX/badsrc
o=$(print "y" | fx AirClient install-engine AirClient $BM 2>&1); rc=$?; print -r -- "$o" | tail -2 >> $LOG
[[ $rc != 0 && $o == *'STOP: sha256 mismatch for s10-engine-wheels.tar: nothing changed'* && ! -e $H1/.local/share/swarmhud-s10-engine && $(snap $H1) == $S0 ]]; ck $? "tampered wheels copy: clean STOP on the sha256 pin, nothing changed"
rm -f $FX/badsrc/*; for f in $B/*; do cp -c $f $FX/badsrc/; done; printf 'x' >> $FX/badsrc/model--config.json
o=$(print "y" | fx AirClient install-engine AirClient $BM 2>&1); rc=$?
[[ $rc != 0 && $o == *'STOP: sha256 mismatch for model file config.json: nothing changed'* && $(snap $H1) == $S0 ]]; ck $? "tampered model file copy: clean STOP, nothing changed"
rm -rf $FX/badsrc; SRC=$B

HC=$H1/.cache/huggingface/hub/models--mlx-community--Qwen3.5-4B-MLX-4bit/snapshots/$SNAPID; mkdir -p $HC
for l in "${(@f)$(cat $B/s10-engine-model.sha256)}"; do f=${l#*  }; cp -c $B/model--$f $HC/$f; done
printf 'x' >> $HC/tokenizer_config.json
print "engine_port=18430" > $H1/.config/swarmhud/engine-s10.conf; chmod 600 $H1/.config/swarmhud/engine-s10.conf
C0=$(shasum -a 256 $H1/.config/swarmhud/engine-s10.conf | cut -c1-64)
S1=$(snap $H1)
T0=$(date +%s)
o=$(print "y" | fx AirClient install-engine AirClient $BM 2>&1); rc=$?; print -r -- "$o" >> $LOG
print "install_seconds=$(( $(date +%s) - T0 ))" >> $LOG
E=$H1/.local/share/swarmhud-s10-engine
[[ $rc == 0 && $o == *'model: 12 files'*'11 reused (sha256 match), 1 local copies rejected (sha256 mismatch), 1 copied from BotMachine, all 12 verified'* ]]; ck $? "AirClient offline install rc=$rc: 11 model files reused from a matching local snapshot, the 1-byte tampered one rejected and replaced from the bundle"
[[ $o == *'engine: mlx 0.32.5 mlx-lm 0.32.2 import cleanly'* ]]; ck $? "mlx 0.32.5 and mlx_lm 0.32.2 import from the venv on the bundled Python 3.13.18 (no PyPI, --require-hashes)"
( cd $E/models/Qwen3.5-4B-MLX-4bit && shasum -a 256 -c -s $B/s10-engine-model.sha256 ); ck $? "installed model = pinned snapshot 32f3e8ecf6 (all 12 sha256)"
grep -qx "home = $E/python/bin" $E/venv/pyvenv.cfg; ck $? "venv home is the bundled Python ($(grep '^home' $E/venv/pyvenv.cfg))"
grep -q 'HF_HUB_OFFLINE=1' $E/run-engine.sh && grep -q 'mlx_lm.server' $E/run-engine.sh && grep -q -- "--host 127.0.0.1 --port $EP" $E/run-engine.sh; ck $? "run-engine.sh: HF_HUB_OFFLINE=1, mlx_lm.server, 127.0.0.1"
[[ $(cat $H1/.config/swarmhud/engine-s10.conf) == "engine_port=18430"$'\n'"engine_cmd=$E/run-engine.sh" ]]; ck $? "engine-s10.conf keeps engine_port and gains engine_cmd=$E/run-engine.sh"
[[ $(tail -c1 $HC/tokenizer_config.json) == x ]]; ck $? "the local HF snapshot was only read, never changed (tampered file still as it was)"
fx AirClient status AirClient 2>&1 | grep -q 'S10 engine on AirClient: installed'; ck $? "status shows the engine installed"
o=$(print "y" | fx AirClient undo-s10 AirClient 2>&1); rc=$?
[[ $rc == 3 && $o == *'run undo-engine on AirClient first: nothing changed'* && -d $E ]]; ck $? "Undo SwarmHUD S10 refuses while the engine is installed (rc $rc)"
print "== live S10 node on the installed engine_cmd (Owner AirClient, temp keychain, fleet key + peer table, no env engine_cmd)" >> $LOG
BIN=$R/target/release/swarmhud-s10-net
mkdir -p $FX/kc; mkfifo $FX/kcfifo
$BIN kc-make $FX/kc < $FX/kcfifo > $FX/kcout &
exec {KFD}>$FX/kcfifo; sleep 1; KCP=$(head -1 $FX/kcout)
nrun() { env HOME=$H1 SWARMHUD_S10_KEYCHAIN=$KCP SWARMHUD_S10_ENGINE_PORT=$EP SWARMHUD_S10_SELF_ADDRS="-,127.0.0.1:28471,127.0.0.1:28472,127.0.0.1:28473" $BIN "$@"; }
nrun key-init --if-missing >> $LOG 2>&1
print -r -- "alphapro - 127.0.0.1:28451 - 127.0.0.1:28453
airhub - 127.0.0.1:28461 - 127.0.0.1:28463
airclient - 127.0.0.1:28471 - 127.0.0.1:28473" | nrun peers-write >> $LOG 2>&1
( nrun serve > $FX/serve.log 2>&1 ) &
LS=$H1/.config/swarmhud/s10-live-state.json; for i in {1..40}; do [[ -s $LS ]] && break; sleep 0.1; done; sleep 1
print -r -- "live state with engine_cmd from engine-s10.conf: $(cat $LS 2>/dev/null)" >> $LOG
[[ -s $LS ]] && ! grep -q '"self_heal": "unavailable"' $LS && grep -q '"mode": "swarm"' $LS; ck $? "with the installed engine_cmd the live S10 Owner is out of SELF-HEAL UNAVAILABLE (mode swarm, self_heal $(sed -n 's/.*"self_heal": "\([a-z_]*\)".*/\1/p' $LS 2>/dev/null))"
cmp -s <(SWARMHUD_S10_LIVE=$LS $R/target/release/swarmhud --dump-json huddy 128x40 2>/dev/null) $R/golden/verify/s9/mockups/huddy-before.json; ck $? "Option C: the HUD dump for that live state is byte-identical to the locked unprovisioned default"
pkill -f "$BIN serve"; sleep 0.5
nrun key-delete >> $LOG 2>&1; nrun peers-delete >> $LOG 2>&1; rm -f $LS
exec {KFD}>&-; sleep 0.5; rm -rf $FX/kc $FX/kcfifo $FX/kcout
print "== real engine start from the installed bundle (offline, port $EP)" >> $LOG
( env -i HOME=$H1 PATH=/usr/bin:/bin HTTP_PROXY=http://127.0.0.1:9 HTTPS_PROXY=http://127.0.0.1:9 nice -n 10 $E/run-engine.sh > $FX/engine.log 2>&1 & )
UP=no; for i in {1..120}; do /usr/bin/curl -s -m 2 -o /dev/null -w '%{http_code}' http://127.0.0.1:$EP/v1/models 2>/dev/null | grep -q 200 && { UP=yes; break; }; sleep 1; done
P=$(/usr/sbin/lsof -nP -iTCP@127.0.0.1:$EP -sTCP:LISTEN -t | head -1)
print "engine up=$UP after $i s pid=$P cmd=$(ps -o command= -p $P 2>/dev/null | cut -c1-200)" >> $LOG
[[ $UP == yes ]]; ck $? "engine_cmd (run-engine.sh) starts the real mlx_lm.server offline from the installed model: /v1/models 200 on 127.0.0.1:$EP"
o=$(/usr/bin/curl -s -m 60 http://127.0.0.1:$EP/v1/chat/completions -H 'Content-Type: application/json' -d '{"messages":[{"role":"user","content":"Say OK."}],"max_tokens":8}' 2>&1); print -r -- "completion: $o" | cut -c1-300 >> $LOG
[[ $o == *choices* ]]; ck $? "the installed engine answers a chat completion"
o=$(print "y" | fx AirClient undo-engine AirClient 2>&1); rc=$?; print -r -- "$o" >> $LOG
[[ $rc == 0 && $o == *"stop the S10 engine (pid $P)"* ]]; ck $? "Undo engine stops the S10 engine it owns (pid $P)"
sleep 0.5; [[ -z $(/usr/sbin/lsof -nP -iTCP@127.0.0.1:$EP -sTCP:LISTEN -t) ]] && ! kill -0 $P 2>/dev/null; ck $? "engine process gone, port $EP closed"
[[ ! -e $E && $(shasum -a 256 $H1/.config/swarmhud/engine-s10.conf | cut -c1-64) == $C0 && $(stat -f %Lp $H1/.config/swarmhud/engine-s10.conf) == 600 ]]; ck $? "Undo engine (prior conf present): engine dir gone, engine-s10.conf byte-exact (sha + mode 600)"
[[ $(snap $H1) == $S1 ]]; ck $? "AirClient home byte-exact to before the install (tree snapshot $S1)"

H2=$(mkhome AlphaPro); S2=$(snap $H2)
o=$(print "y" | fx AlphaPro install-engine AlphaPro $BM 2>&1); rc=$?; print -r -- "$o" | grep 'model:\|engine:\|installed' >> $LOG
[[ $rc == 0 && $o == *'0 reused'*'12 copied from BotMachine, all 12 verified'* ]]; ck $? "AlphaPro (no local snapshot, no prior conf): all 12 model files copied from the bundle and verified"
du -sk $H2/.local/share/swarmhud-s10-engine | awk '{printf "installed_kb=%d\n", $1}' >> $LOG
[[ $(cat $H2/.config/swarmhud/engine-s10.conf) == "engine_cmd=$H2/.local/share/swarmhud-s10-engine/run-engine.sh" ]]; ck $? "engine-s10.conf created with engine_cmd only"
o=$(print "y" | fx AlphaPro install-engine AlphaPro $BM 2>&1); [[ $o == *'already installed'*'nothing changed'* ]]; ck $? "a second install changes nothing"
o=$(print "y" | fx AlphaPro undo-engine AlphaPro 2>&1); rc=$?
[[ $rc == 0 && ! -e $H2/.config/swarmhud/engine-s10.conf && ! -e $H2/.local/share/swarmhud-s10-engine && $(snap $H2) == $S2 ]]; ck $? "Undo engine (no prior conf): engine-s10.conf deleted, home byte-exact"
o=$(fx AlphaPro undo-engine AlphaPro 2>&1); [[ $o == *'not installed on AlphaPro: nothing changed'* ]]; ck $? "undo again: nothing to do"
pkill -f "$FX/home-" 2>/dev/null; rm -rf $FX
[[ ! -e $FX ]]; ck $? "fixture dir removed"
print "S10_P8B_ENGINE_CHECKS=$N FAILED=$F" | tee -a $LOG
[[ $F == 0 ]]
