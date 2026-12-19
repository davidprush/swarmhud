#!/bin/zsh -f
# SwarmHUD S10 on AlphaPro, AirHub, AirClient only (never BotMachine):
#   Consolidated (run on AlphaPro; drives AirHub and AirClient over David's passwordless SSH key):
#     /bin/zsh -f swarmhud-fleet-s10.zsh fleet-install AlphaPro <swarmhud-s10-payload.tgz> <s10-engine-bundle.sha256>
#     /bin/zsh -f swarmhud-fleet-s10.zsh fleet-undo AlphaPro
#     /bin/zsh -f swarmhud-fleet-s10.zsh fleet-update AlphaPro <swarmhud-s10-payload.tgz>
#     /bin/zsh -f swarmhud-fleet-s10.zsh fleet-undo-update AlphaPro
#   Per-Mac subcommands (all use concise summary + simple [y/n] confirmation):
#     /bin/zsh -f swarmhud-fleet-s10.zsh upgrade <Mac> <swarmhud-s10-payload.tgz>
#     /bin/zsh -f swarmhud-fleet-s10.zsh undo-s10 <Mac>
#     /bin/zsh -f swarmhud-fleet-s10.zsh provision <Mac>
#     /bin/zsh -f swarmhud-fleet-s10.zsh undo-provision <Mac>
#     /bin/zsh -f swarmhud-fleet-s10.zsh install-engine <Mac> <s10-engine-bundle.sha256>
#     /bin/zsh -f swarmhud-fleet-s10.zsh undo-engine <Mac>
#     /bin/zsh -f swarmhud-fleet-s10.zsh enable <Mac>
#     /bin/zsh -f swarmhud-fleet-s10.zsh undo <Mac>
#     /bin/zsh -f swarmhud-fleet-s10.zsh status <Mac>
#
# Signing: S10 binaries (swarmhud, swarmhud-s10-net) use distinct identifier com.davidrush.swarmhud.s10.node so
# macOS Application Firewall (socketfilterfw, which keys rules by signing identifier) adds an independent rule for
# swarmhud-s10-net without colliding with S9's swarmhud-s8-net (com.davidrush.swarmhud.node).
# Never touched (except provision: the swarmhud-s10-net fleet key item and, between steps, its wrap key item):
# shell files, network settings, launchd, the firewall's global state and stealth mode.
emulate -L zsh
set -e -u -o pipefail
umask 022

SCRIPT_SELF=${0:A}
MODE=${1:-}
MAC=${2:-}
PAYLOAD=${3:-}
ARG4=${4:-}
case $MAC in
  AlphaPro)  NODE_ID=b08c5cb7 ;;
  AirHub)    NODE_ID=7463f792 ;;
  AirClient) NODE_ID=a3c1c12a ;;
  BotMachine) print -u2 "swarmhud-fleet-s10: BotMachine is the build, test and sim host; SwarmHUD S10 is not installed there: nothing changed"; exit 2 ;;
  *) print -u2 "swarmhud-fleet-s10: unknown Mac '$MAC' (AlphaPro, AirHub, AirClient)"; exit 2 ;;
esac
UPPER=${(U)MAC}
S9BASE=$HOME/.local/share/swarmhud-s8
S9MAN=$S9BASE/.install-manifest
S9SUMS=$S9BASE/SHA256SUMS
S9NODE=$S9BASE/bin/swarmhud-s8-net
CONF_DIR=$HOME/.config/swarmhud
S9CONF=$CONF_DIR/node-s8.conf
LINK=$HOME/.local/bin/swarmhud
B10=$HOME/.local/share/swarmhud-s10
M10=$B10/.install-manifest
NODE10=$B10/bin/swarmhud-s10-net
CONF=$CONF_DIR/remote-admin-s10.conf
RB=$HOME/.local/share/swarmhud-s10-remote
MAN=$RB/.manifest
BAK=$RB/backup/remote-admin-s10.conf
IDENT=com.davidrush.swarmhud.s10.node
IDENT_S9=com.davidrush.swarmhud.node
SFW=/usr/libexec/ApplicationFirewall/socketfilterfw
# Fixture hook for tools/s10_fleet_fixture_test.sh: honoured only inside its fixture homes on BotMachine, never on a real Mac.
if [[ -n ${SWARMHUD_FLEET_FIXTURE_FW:-} && $HOME == */tmp/s8fleet_fx/home-* ]]; then SFW=$SWARMHUD_FLEET_FIXTURE_FW; fi
FW=off
RULE=none

die() { print -u2 "swarmhud-fleet-s10: $1"; exit ${2:-1}; }
sha() { shasum -a 256 $1 | cut -d' ' -f1; }

preflight() {
  [[ $(uname -s) == Darwin ]] || die "not macOS: nothing changed" 10
  [[ $(uname -m) == arm64 ]] || die "not Apple Silicon (arm64): nothing changed" 10
  local host
  host=$(scutil --get LocalHostName 2>/dev/null || hostname -s)
  host=${(L)host}
  [[ $host == ${(L)MAC}* ]] || die "this Mac is '$host', not $MAC: nothing changed" 11
  [[ $(id -un) == david ]] || die "run as david (this is $(id -un)): nothing changed" 12
}

approve() {
  local what=${1:-action} reply=""
  if [[ ${SWARMHUD_S10_AUTO_YES:-0} == 1 ]]; then print "approved ($what)"; return 0; fi
  print -n "Proceed? [y/n] "
  IFS= read -r reply || reply=""
  case $reply in
    y|Y) print "approved" ;;
    *) die "$what declined: nothing changed" 4 ;;
  esac
}

fw_read() {
  FW_STATE_TEXT=$($SFW --getglobalstate 2>&1) || die "could not read the Application Firewall state ($SFW): nothing changed" 6
  FW_STEALTH_TEXT=$($SFW --getstealthmode 2>&1) || die "could not read the firewall stealth mode ($SFW): nothing changed" 6
  case $FW_STATE_TEXT in
    *"(State = 0)"*) FW=off ;;
    *"(State = 1)"*|*"(State = 2)"*) FW=on ;;
    *) die "unrecognised firewall state '$FW_STATE_TEXT': nothing changed" 6 ;;
  esac
}

fw_rule() {
  local bin=$1 i
  local -a L
  L=("${(@f)$($SFW --listapps 2>&1)}") || die "could not list the firewall rules ($SFW): nothing changed" 6
  RULE=none
  for (( i = 1; i <= $#L; i++ )); do
    if [[ ${L[i]% } == *" : $bin" ]]; then
      case ${L[i+1]:-} in
        *"Block incoming"*) RULE=blocked ;;
        *"Allow incoming"*) RULE=allowed ;;
        *) die "unrecognised firewall rule line for $bin: '${L[i+1]:-}'" 6 ;;
      esac
    fi
  done
}

fw_same() {
  local s0=$FW_STATE_TEXT t0=$FW_STEALTH_TEXT
  fw_read
  [[ $FW_STATE_TEXT == "$s0" && $FW_STEALTH_TEXT == "$t0" ]] || die "firewall state or stealth mode changed unexpectedly (now '$FW_STATE_TEXT' / '$FW_STEALTH_TEXT')" 7
}

fw_restore() {
  local want=$1
  fw_rule $NODE10
  [[ $RULE == "$want" ]] && return 0
  case $want in
    none) sudo $SFW --remove $NODE10 ;;
    allowed) if [[ $RULE == none ]]; then sudo $SFW --add $NODE10; fi; sudo $SFW --unblockapp $NODE10 ;;
    blocked) if [[ $RULE == none ]]; then sudo $SFW --add $NODE10; fi; sudo $SFW --blockapp $NODE10 ;;
  esac
  fw_rule $NODE10
  [[ $RULE == "$want" ]]
}

conf_value() { [[ -f $CONF ]] && sed -n "s/^$1=//p" $CONF | head -1; }

s9_check() {
  local l kind a b
  [[ -f $S9MAN ]] && grep -qx "stage s9" $S9MAN || die "SwarmHUD S9 is not installed on $MAC (no stage s9 manifest): nothing changed" 13
  for l in "${(@f)$(cat $S9MAN)}"; do
    kind=${l%% *}; a=${${l#* }%% *}; b=${l##* }
    if [[ $kind == file ]]; then
      [[ -f $a && $(sha $a) == $b ]] || die "S9 file $a is missing or differs from the S9 manifest: nothing changed" 13
    fi
  done
  [[ -f $S9SUMS ]] && ( cd $S9BASE && shasum -a 256 -c -s SHA256SUMS ) || die "S9 binaries do not match $S9SUMS: nothing changed" 13
  [[ -f $S9CONF ]] && grep -qx "node_id=$NODE_ID" $S9CONF || die "$S9CONF does not carry node_id=$NODE_ID (the live S9 state of $MAC): nothing changed" 13
  S9ROLES=$(sed -n 's/^roles=//p' $S9CONF | head -1)
  S9PEERS=$(sed -n 's/^peers=//p' $S9CONF | head -1)
  [[ -L $LINK && $(readlink $LINK) == $S9BASE/bin/swarmhud ]] || die "$LINK does not point at the S9 swarmhud: nothing changed" 13
  fw_read
  if [[ $FW == on ]]; then
    fw_rule $S9NODE
    [[ $RULE == allowed ]] || die "the S9 firewall rule for $S9NODE is '$RULE', not allowed: nothing changed" 13
  fi
}

do_upgrade() {
  preflight
  [[ -e $B10 ]] && die "SwarmHUD S10 is already installed on $MAC (run undo-s10 to go back to S9): nothing changed" 3
  s9_check
  [[ -n $PAYLOAD && -f $PAYLOAD ]] || die "payload '$PAYLOAD' not found: nothing changed" 2
  local st P b want_id prior=off
  st=$(mktemp -d /tmp/swarmhud-s10-stage.XXXXXX)
  trap "rm -rf '$st'" EXIT
  tar -xzf $PAYLOAD -C $st 2>/dev/null || die "could not unpack $PAYLOAD: nothing changed" 5
  P=$st/swarmhud-s10
  [[ -f $P/SHA256SUMS ]] && ( cd $P && shasum -a 256 -c -s SHA256SUMS ) || die "payload binaries do not match its SHA256SUMS: nothing changed" 5
  for b in swarmhud swarmhud-s10-net swarmhud-s8-net; do
    [[ -f $P/bin/$b ]] || die "payload has no bin/$b: nothing changed" 5
    want_id=$IDENT
    if [[ $b == swarmhud-s8-net ]]; then want_id=$IDENT_S9; fi
    # Pass 9b: read ALL of codesign's output first (no codesign|grep -q SIGPIPE race under pipefail).
    # Pass 10: S10 binaries use distinct IDENT (com.davidrush.swarmhud.s10.node) != IDENT_S9 (com.davidrush.swarmhud.node).
    CS=$(/usr/bin/codesign -dv $P/bin/$b 2>&1) || true
    [[ $'\n'$CS$'\n' == *$'\nIdentifier='$want_id$'\n'* ]] || die "payload bin/$b is not signed as $want_id: nothing changed" 5
    codesign --verify $P/bin/$b 2>/dev/null || die "payload bin/$b fails codesign --verify: nothing changed" 5
  done
  [[ $(sha $P/bin/swarmhud-s8-net) == $(sha $S9NODE) ]] || die "the payload's swarmhud-s8-net differs from the installed S9 one: nothing changed" 5
  if [[ $FW == on ]]; then fw_rule $NODE10; prior=$RULE; fi
  print "SwarmHUD S9 -> S10 upgrade on $MAC"
  print "  S9 now:       node_id=$NODE_ID roles=$S9ROLES peers=$S9PEERS ($S9CONF is not touched)"
  print "  will add:     $B10/bin/swarmhud and $B10/bin/swarmhud-s10-net (signed $IDENT)"
  print "  will relink:  $LINK -> $B10/bin/swarmhud (now -> $S9BASE/bin/swarmhud)"
  print "  kept as is:   S9 install in $S9BASE and its firewall rule ($IDENT_S9); remote management stays read"
  if [[ $FW == on ]]; then print "  firewall:     on; will allow $NODE10 (prior rule: $prior; asks for sudo password); global state and stealth mode unchanged"
  else print "  firewall:     off; no rule is added"; fi
  approve "upgrade on $MAC"
  local N=$B10.new f
  rm -rf $N
  mkdir -p $N/bin 2>/dev/null || die "could not create $N: nothing changed" 8
  if ! cp -p $P/bin/swarmhud $P/bin/swarmhud-s10-net $N/bin/ 2>/dev/null; then rm -rf $N; die "could not copy the S10 binaries: rolled back, $MAC is fully S9" 8; fi
  ( cd $N && shasum -a 256 bin/swarmhud bin/swarmhud-s10-net > SHA256SUMS )
  {
    print "stage s10"
    print "mac $MAC"
    print "node_id $NODE_ID"
    print "s9link $LINK $S9BASE/bin/swarmhud"
    for f in $S9MAN $S9SUMS $S9CONF $S9BASE/bin/*(.N); do print "s9file $f $(sha $f)"; done
    print "fw $NODE10 $([[ $FW == on ]] && print $prior || print off)"
    print "link $LINK $B10/bin/swarmhud"
  } > $N/.install-manifest
  rm -rf $st; trap - EXIT
  if ! mv $N $B10 2>/dev/null; then rm -rf $N; die "could not move $N into place: rolled back, $MAC is fully S9" 8; fi
  la_build_app_bundle
  if [[ $FW == on && $prior != allowed ]]; then
    local fwok=1 fwerr=""
    if [[ $prior == none ]]; then sudo $SFW --add $NODE10 || { fwok=0; fwerr="--add failed"; }; fi
    if [[ $fwok == 1 ]]; then sudo $SFW --unblockapp $NODE10 || { fwok=0; fwerr="--unblockapp failed"; }; fi
    if [[ $fwok == 1 ]]; then
      fw_same
      fw_rule $NODE10
      if [[ $RULE != allowed ]]; then fwok=0; fwerr="rule for $NODE10 is '$RULE' after --unblockapp"; fi
    fi
    if [[ $fwok == 1 ]]; then
      fw_rule $S9NODE
      if [[ $RULE != allowed ]]; then fwok=0; fwerr="S9 rule for $S9NODE changed to '$RULE'"; fi
    fi
    if [[ $fwok == 0 ]]; then
      print -u2 "swarmhud-fleet-s10: firewall detail: $fwerr"
      if fw_restore $prior 2>/dev/null; then
        rm -rf $B10
        die "STOP: the firewall step failed: rolled back, $MAC is fully S9 (symlink, S9 install and firewall rule as before)" 7
      fi
      die "STOP: the firewall step failed and the rule could not be put back: $MAC still runs S9 (symlink unchanged); run undo-s10 on $MAC to remove $B10 and restore the rule" 7
    fi
    print "firewall: $NODE10 may accept incoming connections (prior rule: $prior); global state and stealth mode unchanged"
  fi
  ln -sfh $B10/bin/swarmhud $LINK
  [[ $(readlink $LINK) == $B10/bin/swarmhud ]] || die "STOP: $LINK did not take the S10 target: run undo-s10 on $MAC" 8
  $LINK fleet --help > /dev/null 2>&1 || die "STOP: the S10 swarmhud does not run: run undo-s10 on $MAC" 8
  print "complete" >> $M10
  print "upgraded: $MAC runs SwarmHUD S10 (node_id=$NODE_ID roles=$S9ROLES kept; remote management read)"
  print "try: swarmhud fleet --help"
}

do_undo10() {
  preflight
  if [[ ! -e $B10 && ! -e $B10.new ]]; then print "SwarmHUD S10 is not installed on $MAC: nothing to undo"; return 0; fi
  [[ -f $MAN ]] && die "remote management is enabled on $MAC: run undo on $MAC first: nothing changed" 3
  [[ -f $PVMAN ]] && die "S10 provisioning is done on $MAC: run undo-provision on $MAC first: nothing changed" 3
  [[ -e $ENG ]] && die "the S10 engine is installed on $MAC: run undo-engine on $MAC first: nothing changed" 3
  if [[ ! -e $B10 && -e $B10.new ]]; then
    print "Undo SwarmHUD S10 on $MAC: remove unfinished $B10.new"
    approve "undo on $MAC"
    rm -rf $B10.new
    print "undone: $MAC is back to SwarmHUD S9"
    return 0
  fi
  [[ -f $M10 ]] && grep -qx "stage s10" $M10 || die "$M10 is missing: nothing changed" 5
  local l kind a b s9t="" prior=off
  for l in "${(@f)$(cat $M10)}"; do
    kind=${l%% *}; a=${${l#* }%% *}; b=${l##* }
    case $kind in
      s9file) [[ -f $a && $(sha $a) == $b ]] || die "S9 file $a changed since the upgrade, so the undo could not be byte-exact: nothing changed" 5 ;;
      s9link) s9t=$b ;;
      fw) prior=$b ;;
    esac
  done
  [[ -n $s9t && -f $s9t ]] || die "the S9 swarmhud recorded in $M10 is missing: nothing changed" 5
  if [[ -e $LINK || -L $LINK ]]; then
    [[ -L $LINK && ( $(readlink $LINK) == $B10/bin/swarmhud || $(readlink $LINK) == $s9t ) ]] || die "$LINK was changed after the upgrade: nothing changed" 5
  fi
  local fwchange=0
  if [[ $prior != off ]]; then fw_read; fw_rule $NODE10; [[ $RULE == "$prior" ]] || fwchange=1; fi
  print "Undo SwarmHUD S10 on $MAC: back to the exact S9 state recorded at upgrade"
  print "  relink $LINK -> $s9t, remove $B10"
  if [[ $fwchange == 1 ]]; then print "  firewall: rule for $NODE10 back to '$prior' (now '$RULE'; asks for sudo password); global state and stealth mode unchanged"; fi
  approve "undo S10 on $MAC"
  if [[ $fwchange == 1 ]]; then
    fw_restore $prior || die "STOP: the firewall rule for $NODE10 could not be put back to '$prior': S10 left in place, run undo-s10 again" 7
    fw_same
    if [[ $FW == on ]]; then
      fw_rule $S9NODE
      [[ $RULE == allowed ]] || die "STOP: S9 firewall rule for $S9NODE became '$RULE' during undo" 7
    fi
    print "firewall: rule for $NODE10 restored to its prior state ($prior)"
  fi
  ln -sfh $s9t $LINK
  rm -rf $B10 $B10.new
  rm -f $CONF_DIR/s10-live-state.json
  [[ $(readlink $LINK) == $s9t ]] || die "STOP: $LINK did not take the S9 target" 8
  print "undone: $MAC is back to SwarmHUD S9 exactly as before the upgrade"
}

do_enable() {
  preflight
  [[ -f $M10 ]] && grep -qx "stage s10" $M10 || die "SwarmHUD S10 is not installed on $MAC (run upgrade first): nothing changed" 13
  if [[ -f $MAN ]]; then
    print "S10 remote management is already enabled on $MAC (remote_admin=$(conf_value remote_admin), log_sharing=$(conf_value log_sharing)): nothing changed"
    print "To change it, run undo remote management first."
    return 0
  fi
  print "SwarmHUD S10 remote management on $MAC"
  print "  now:    remote_admin=read (other nodes can only read status, roles, engine, model and fit)"
  print "  after:  remote_admin=manage in $CONF"
  if [[ -e $CONF ]]; then print "  a file already at $CONF is moved to $BAK and put back by undo"; fi
  local reply="" LOGS T PRIOR
  if [[ ${SWARMHUD_S10_AUTO_YES:-0} == 1 && -n ${SWARMHUD_S10_LOG_SHARING:-} ]]; then
    LOGS=$SWARMHUD_S10_LOG_SHARING
  else
    print -n "Also share a short redacted log tail with enrolled nodes? [y/n] "
    IFS= read -r reply || reply=""
    case $reply in y|Y|yes) LOGS=true ;; ""|n|N|no) LOGS=false ;; *) die "answer '$reply' not understood (y or n): nothing changed" 8 ;; esac
  fi
  approve "enabling remote management on $MAC (log_sharing=$LOGS)"
  [[ -d $CONF_DIR ]] || die "$CONF_DIR is missing (S9 creates it): nothing changed" 13
  T=$(mktemp $CONF_DIR/.remote-admin-s10.XXXXXX)
  {
    print "# SwarmHUD S10 remote management (written by swarmhud-fleet-s10.zsh; removed by its undo)"
    print "remote_admin=manage"
    print "log_sharing=$LOGS"
  } > $T
  chmod 644 $T
  mkdir -p $RB/backup
  PRIOR="prior none"
  if [[ -e $CONF || -L $CONF ]]; then
    PRIOR="prior present $(sha $CONF)"
    mv $CONF $BAK
  fi
  mv $T $CONF
  {
    print "stage s10"
    print "mac $MAC"
    print "$PRIOR"
    print "file $CONF $(sha $CONF)"
  } > $MAN
  print "enabled: remote_admin=manage log_sharing=$LOGS on $MAC"
}

do_undo_rm() {
  preflight
  if [[ ! -f $MAN ]]; then print "S10 remote management is not enabled on $MAC: nothing changed"; return 0; fi
  local WANT PRIOR
  WANT=$(awk -v c="file $CONF " 'index($0, c) == 1 { print $NF }' $MAN)
  [[ -n $WANT && -f $CONF && $(sha $CONF) == "$WANT" ]] || die "$CONF is missing or was edited after enable: nothing changed" 5
  PRIOR=$(grep "^prior " $MAN)
  if [[ $PRIOR == "prior present "* ]]; then
    [[ -f $BAK && $(sha $BAK) == "${PRIOR##* }" ]] || die "the backup $BAK is missing or differs: nothing changed" 5
  fi
  print "Undo SwarmHUD S10 remote management on $MAC: remove $CONF and $RB"
  if [[ $PRIOR == "prior present "* ]]; then print "  and put the earlier $CONF back"; fi
  approve "undo remote management on $MAC"
  rm -f $CONF
  if [[ $PRIOR == "prior present "* ]]; then mv $BAK $CONF; fi
  rm -rf $RB
  print "undone: $MAC is back to remote_admin=read"
}

PV=$HOME/.local/share/swarmhud-s10-provision
PVMAN=$PV/.manifest
PEERS=$CONF_DIR/fleet-s10-peers.txt
SSHC=(ssh -o BatchMode=yes -o ConnectTimeout=10)
KEYF=$HOME/.ssh/David-$MAC-id_ed25519
if [[ -f $KEYF ]]; then SSHC+=(-i $KEYF -o IdentitiesOnly=yes); fi
# Fixture hook for tools/s10_p5_fleet_e2e.sh: honoured only inside its fixture homes on BotMachine, never on a real Mac.
if [[ -n ${SWARMHUD_S10_SSH_CMD:-} && $HOME == */tmp/s8fleet_fx/home-* ]]; then SSHC=(${=SWARMHUD_S10_SSH_CMD}); fi
SELF=$CONF_DIR/s10-self-peers.txt
SEALED=$CONF_DIR/s10-sealed-key.bin
WPUB=$CONF_DIR/s10-wrap.pub
RCFG='~/.config/swarmhud'

# Resolve remote SSH target (prefers <name>.local, falls back to static LAN IP for AirHub/AirClient).
typeset -A RHOST_CACHE
rhost() {
  local m=${(L)1} ip=""
  if [[ -n ${RHOST_CACHE[$m]:-} ]]; then print -r -- ${RHOST_CACHE[$m]}; return 0; fi
  if [[ -n ${SWARMHUD_S10_SSH_CMD:-} && $HOME == */tmp/s8fleet_fx/home-* ]]; then
    RHOST_CACHE[$m]="david@$m.local"
    print -r -- "david@$m.local"
    return 0
  fi
  case $m in
    alphapro) ip=192.168.86.105 ;;
    airhub) ip=192.168.86.28 ;;
    airclient) ip=192.168.86.45 ;;
  esac
  if $SSHC -o ConnectTimeout=3 "david@$m.local" true < /dev/null 2>/dev/null; then
    RHOST_CACHE[$m]="david@$m.local"
  elif [[ -n $ip ]] && $SSHC -o ConnectTimeout=3 "david@$ip" true < /dev/null 2>/dev/null; then
    RHOST_CACHE[$m]="david@$ip"
  else
    RHOST_CACHE[$m]="david@$m.local"
  fi
  print -r -- ${RHOST_CACHE[$m]}
}

rcat() { local h=$(rhost $1); $SSHC "$h" "cat $RCFG/$2 2>/dev/null || echo S10-MISSING" < /dev/null; }
rput() { local h=$(rhost $1); $SSHC "$h" "umask 077; cat > $RCFG/$2.tmp && mv $RCFG/$2.tmp $RCFG/$2"; }
rrm() { local h=$(rhost $1); $SSHC "$h" "rm -f $RCFG/s10-sealed-key.bin $RCFG/fleet-s10-peers.txt" < /dev/null > /dev/null 2>&1 || true; }

do_provision() {
  [[ -f $M10 ]] && grep -qx "stage s10" $M10 || die "SwarmHUD S10 is not installed on $MAC (run upgrade first): nothing changed" 13
  if [[ -f $PVMAN ]] && grep -qx "phase=done" $PVMAN; then print "S10 provisioning is already done on $MAC: nothing changed"; return 0; fi
  local had w
  had=$($NODE10 key-status) || die "STOP: could not read this Mac's login keychain (unlock login keychain first): nothing changed" 5
  if [[ $MAC == AlphaPro ]]; then provision_alphapro "$had"; return; fi
  w=$($NODE10 wrap-status) || die "STOP: could not read this Mac's login keychain: nothing changed" 5
  if [[ ! -f $PVMAN ]]; then
    [[ -e $PEERS ]] && die "a peer table is already at $PEERS but there is no provisioning record: nothing changed" 3
    [[ $had == *"present=no"* ]] || die "a swarm key item is already on $MAC but there is no provisioning record: nothing changed" 3
    [[ $w == *"wrap=no"* ]] || die "a wrap key item is already on $MAC but there is no provisioning record: nothing changed" 3
    print "SwarmHUD S10 provisioning on $MAC, step 1 of 2 (prepare)"
    print "  key:    creates temporary P-256 wrap key in this Mac's login keychain"
    print "  files:  $WPUB and $SELF (AlphaPro reads both over SSH)"
    approve "provisioning step 1 on $MAC"
    mkdir -p $PV
    print "stage s10-provision\nphase=prepared\npeer_table=$PEERS" > $PVMAN
    { $NODE10 wrap-init && $NODE10 peers-self > $SELF.tmp && chmod 644 $SELF.tmp && mv $SELF.tmp $SELF; } || { $NODE10 wrap-delete > /dev/null 2>&1 || true; rm -f $SELF $SELF.tmp; rm -rf $PV; die "STOP: preparing the wrap key failed: nothing left behind" 5; }
    print "step 1 of 2 done on $MAC."
    return 0
  fi
  [[ -f $SEALED ]] || die "STOP: AlphaPro has not sealed the fleet key for $MAC yet. Run provision on AlphaPro first: nothing changed" 3
  [[ -f $PEERS ]] || die "STOP: the peer table from AlphaPro is missing on $MAC. Run provision on AlphaPro again: nothing changed" 3
  print "SwarmHUD S10 provisioning on $MAC, step 2 of 2 (finish)"
  print "  key:    opens sealed fleet key with this Mac's wrap key and stores it in login keychain (never shown)"
  print "  then:   deletes $SEALED, $WPUB and the wrap key"
  approve "provisioning step 2 on $MAC"
  $NODE10 unseal || die "STOP: the sealed key did not open (see the line above): nothing changed" 5
  rm -f $SELF
  print "stage s10-provision\nphase=done\npeer_table=$PEERS" > $PVMAN
  print "provisioned: $MAC has the fleet key item and the peer table; no sealed blob or wrap key is left."
}

provision_alphapro() {
  local had=$1 lines="" m o p
  typeset -A PUBS
  if [[ -f $PVMAN ]]; then die "an unfinished S10 provisioning record is on AlphaPro: run undo-provision on AlphaPro first: nothing changed" 3; fi
  [[ -e $PEERS ]] && die "a peer table is already at $PEERS but there is no provisioning record: nothing changed" 3
  [[ $had == *"present=no"* ]] || die "a swarm key item is already on $MAC but there is no provisioning record: nothing changed" 3
  o=$($NODE10 peers-self) || die "STOP: could not read this Mac's addresses: nothing changed" 5
  lines+="$o"$'\n'
  for m in airhub airclient; do
    p=$(rcat $m s10-wrap.pub) || die "STOP: SSH to $m failed (not reachable or key refused): nothing changed" 5
    [[ $p == *S10-MISSING* ]] && die "STOP: $m has no wrap public key yet. Run provision on $m first (step 1): nothing changed" 3
    PUBS[$m]=$p
    o=$(rcat $m s10-self-peers.txt) || die "STOP: SSH to $m failed (not reachable or key refused): nothing changed" 5
    [[ $o == *S10-MISSING* ]] && die "STOP: $m has no address file yet. Run provision on $m first (step 1): nothing changed" 3
    lines+="$o"$'\n'
  done
  print "SwarmHUD S10 provisioning on AlphaPro (seal)"
  print "  key:    creates the fleet key in AlphaPro's login keychain (never shown)"
  print "  seal:   seals it to AirHub and AirClient wrap public keys (P-256 ECIES; only ciphertext crosses SSH)"
  print "  peers:  writes Thunderbolt Bridge, Ethernet, Wi-Fi addresses into $PEERS on all 3 Macs"
  approve "provisioning (seal) on AlphaPro"
  mkdir -p $PV
  print "stage s10-provision\nphase=done\nkey_item=added\npeer_table=$PEERS" > $PVMAN
  undo_a() { rrm airhub; rrm airclient; $NODE10 key-delete > /dev/null 2>&1 || true; $NODE10 peers-delete > /dev/null 2>&1 || true; rm -rf $PV; }
  $NODE10 key-init --if-missing || { undo_a; die "STOP: key-init failed: nothing left behind" 5; }
  print -rn -- "$lines" | $NODE10 peers-write || { undo_a; die "STOP: the peer table was refused: nothing left behind" 5; }
  for m in airhub airclient; do
    print -r -- $PUBS[$m] | $NODE10 seal | rput $m s10-sealed-key.bin || { undo_a; die "STOP: sealing for $m or the SSH copy to $m failed: nothing left behind on any Mac" 5; }
    rput $m fleet-s10-peers.txt < $PEERS || { undo_a; die "STOP: the SSH copy of the peer table to $m failed: nothing left behind on any Mac" 5; }
  done
  print "provisioned: AlphaPro has the fleet key item and the peer table; sealed copies are on AirHub and AirClient."
}

do_undo_pv() {
  if [[ ! -f $PVMAN ]]; then print "S10 provisioning is not done on $MAC: nothing changed"; return 0; fi
  print "Undo SwarmHUD S10 provisioning on $MAC: delete the fleet key item, any wrap key, $PEERS and provisioning files"
  approve "undo provisioning on $MAC"
  $NODE10 key-delete
  $NODE10 wrap-delete
  $NODE10 peers-delete
  rm -f $CONF_DIR/s10-live-state.json $SELF $SELF.tmp
  rm -rf $PV
  print "undone: $MAC has no S10 key item, no wrap key, no sealed blob and no peer table"
}

ENG=$HOME/.local/share/swarmhud-s10-engine
EMAN=$ENG/.install-manifest
ECONF=$CONF_DIR/engine-s10.conf
EBAK=$ENG/backup-engine-s10.conf
EMODEL=Qwen3.5-4B-MLX-4bit
ESNAP=32f3e8ecf65426fc3306969496342d504bfa13f3
EHF=$HOME/.cache/huggingface/hub/models--mlx-community--$EMODEL/snapshots/$ESNAP
ESRCDIR=/Users/Shared/GrokProjects/swarmhud/runtimes/s10-engine-bundle
EPORT=18430
ENEED_KB=10485760
ESIZE="download about 3.0 GB (Python 3.13.18 25 MB, 40 wheels 120 MB, model 2.9 GB); installed about 3.5 GB"
ESRC="" EFREE=""
# Fixture hooks for tools/s10_p8b_engine_install_test.sh and full-chain/fleet tests: honoured only inside fixture homes.
if [[ $HOME == */tmp/s10p8b_fx/home-* || $HOME == */tmp/s10p8c_fx/home-* || $HOME == */tmp/p8cfc/tmp/s8fleet_fx/home-* || $HOME == */tmp/s8fleet_fx/home-* ]]; then ESRC=${SWARMHUD_S10_ENGINE_SRC:-}; EFREE=${SWARMHUD_S10_FREE_KB:-}; EPORT=${SWARMHUD_S10_ENGINE_PORT:-18430}; fi

efetch() {
  if [[ -n $ESRC ]]; then cp $ESRC/$1 $2 2>/dev/null
  else scp -q -B -o ConnectTimeout=10 ${KEYF:+-i} ${KEYF:+$KEYF} ${KEYF:+-o} ${KEYF:+IdentitiesOnly=yes} "david@botmachine.local:$ESRCDIR/$1" $2 < /dev/null; fi
}
erestore() {
  local t p
  for t in $CONF_DIR/.engine-s10.??????(N); do rm -f $t; done
  [[ -f $EMAN ]] || return 0
  p=$(grep -m1 "^prior " $EMAN || true)
  if [[ $p == "prior present "* ]]; then [[ -f $EBAK && $(sha $EBAK) == ${p##* } ]] || return 1; rm -f $ECONF; cp -p $EBAK $ECONF
  elif [[ $p == "prior none" ]]; then rm -f $ECONF; fi
}
eabort() { trap - INT TERM HUP; erestore || true; rm -rf $ENG; die "STOP: $1: nothing changed" 9; }
eng_pid() { { /usr/sbin/lsof -nP -iTCP@127.0.0.1:$EPORT -sTCP:LISTEN -t 2>/dev/null || true; } | head -1; }

do_install_engine() {
  preflight
  [[ -f $M10 ]] && grep -qx "stage s10" $M10 || die "SwarmHUD S10 is not installed on $MAC (run upgrade first): nothing changed" 13
  if [[ -f $EMAN ]] && grep -qx complete $EMAN; then print "the S10 engine is already installed on $MAC ($ENG): nothing changed"; return 0; fi
  [[ -e $ENG ]] && die "STOP: $ENG is there but is not a complete S10 engine install (an earlier install was interrupted). Run undo-engine on $MAC first, then install-engine again: nothing changed" 3
  local BM=$PAYLOAD free l h f n=0 reuse=0 fetched=0 rejected=0
  [[ -n $BM && -f $BM ]] || die "bundle manifest '$BM' not found: nothing changed" 2
  for l in "${(@f)$(cat $BM)}"; do [[ $l =~ '^[0-9a-f]{64}  [A-Za-z0-9._-]+$' ]] || die "bundle manifest line not understood: nothing changed" 2; done
  for f in s10-engine-python-3.13.18.tgz s10-engine-wheels.tar s10-engine-model.sha256 model--model.safetensors; do grep -q "  $f\$" $BM || die "bundle manifest has no $f: nothing changed" 2; done
  if [[ -n $EFREE ]]; then free=$EFREE; else free=$(df -k $HOME | awk 'NR==2 {print $4}'); fi
  [[ $free == <-> ]] || die "could not read the free disk space on $HOME: nothing changed" 9
  print "SwarmHUD S10 engine install on $MAC (S3 MLX engine, offline from BotMachine over the LAN)"
  print "  size:    $ESIZE"
  print "  free:    $(( free / 1048576 )) GB free on $HOME (needs at least 10 GB)"
  if (( free < ENEED_KB )); then die "STOP: only $(( free / 1048576 )) GB free on $HOME; the S10 engine needs at least 10 GB free. Free some space and run again: nothing changed" 9; fi
  print "  will add: $ENG (Python 3.13.18, venv with mlx 0.32.5 + mlx-lm 0.32.2, $EMODEL snapshot ${ESNAP[1,10]}, run-engine.sh)"
  print "            and set engine_cmd in $ECONF (offline, no sudo, no launchd; every file sha256-checked)"
  approve "engine install on $MAC"
  trap 'eabort "interrupted"' INT TERM HUP
  mkdir -p $ENG/dl $ENG/models/$EMODEL || eabort "could not create $ENG"
  for f in s10-engine-python-3.13.18.tgz s10-engine-wheels.tar s10-engine-model.sha256; do
    h=$(awk -v f=$f '$2 == f {print $1}' $BM)
    efetch $f $ENG/dl/$f || eabort "could not copy $f from BotMachine (SSH or network)"
    [[ $(sha $ENG/dl/$f) == $h ]] || eabort "sha256 mismatch for $f"
  done
  for l in "${(@f)$(cat $ENG/dl/s10-engine-model.sha256)}"; do
    h=${l%%  *}; f=${l#*  }; n=$((n+1))
    [[ $(awk -v f=model--$f '$2 == f {print $1}' $BM) == $h ]] || eabort "model manifest and bundle manifest disagree on $f"
    if [[ -f $EHF/$f ]]; then
      if [[ $(sha $EHF/$f) == $h ]]; then cp -c $EHF/$f $ENG/models/$EMODEL/$f 2>/dev/null || cp $EHF/$f $ENG/models/$EMODEL/$f; reuse=$((reuse+1)); else rejected=$((rejected+1)); fi
    fi
    if [[ ! -f $ENG/models/$EMODEL/$f ]]; then efetch model--$f $ENG/models/$EMODEL/$f || eabort "could not copy model file $f from BotMachine"; fetched=$((fetched+1)); fi
    [[ $(sha $ENG/models/$EMODEL/$f) == $h ]] || eabort "sha256 mismatch for model file $f"
  done
  print "model: $n files at snapshot ${ESNAP[1,10]}: $reuse reused (sha256 match), $rejected local copies rejected (sha256 mismatch), $fetched copied from BotMachine, all $n verified"
  tar -xzf $ENG/dl/s10-engine-python-3.13.18.tgz -C $ENG 2>/dev/null || eabort "could not unpack Python 3.13.18"
  [[ $($ENG/python/bin/python3.13 -c 'import sys; print(sys.version.split()[0])' 2>/dev/null) == 3.13.18 ]] || eabort "the bundled Python 3.13.18 does not run"
  mkdir -p $ENG/dl/wh && tar -xf $ENG/dl/s10-engine-wheels.tar -C $ENG/dl/wh 2>/dev/null || eabort "could not unpack the wheels"
  $ENG/python/bin/python3.13 -m venv $ENG/venv > /dev/null 2>&1 || eabort "could not create the venv"
  env PIP_NO_INDEX=1 PIP_DISABLE_PIP_VERSION_CHECK=1 PIP_NO_CACHE_DIR=1 HF_HUB_OFFLINE=1 $ENG/venv/bin/python -m pip install -q --no-index --find-links $ENG/dl/wh --require-hashes -r $ENG/dl/wh/requirements-s10-engine.txt > $ENG/dl/pip.log 2>&1 || { tail -3 $ENG/dl/pip.log >&2; eabort "the offline wheel install failed"; }
  l=$(env HF_HUB_OFFLINE=1 $ENG/venv/bin/python -c 'import mlx.core as mx, mlx_lm, importlib.metadata as m; print("mlx", m.version("mlx"), "mlx-lm", m.version("mlx-lm"))' 2>&1) || eabort "mlx or mlx_lm does not import ($l)"
  [[ -x $ENG/venv/bin/mlx_lm.server ]] || eabort "the venv has no mlx_lm.server"
  print "engine: $l import cleanly (venv on the bundled Python 3.13.18)"
  rm -rf $ENG/dl
  {
    print '#!/bin/sh'
    print "E=$ENG"
    print 'export HF_HUB_OFFLINE=1 TRANSFORMERS_OFFLINE=1 HF_HUB_DISABLE_TELEMETRY=1'
    print 'exec "$E/venv/bin/mlx_lm.server" --model "$E/models/'$EMODEL'" --host 127.0.0.1 --port '$EPORT
  } > $ENG/run-engine.sh
  chmod 755 $ENG/run-engine.sh
  [[ -d $CONF_DIR ]] || eabort "$CONF_DIR is missing (S9 creates it)"
  local prior="prior none" T
  if [[ -e $ECONF || -L $ECONF ]]; then prior="prior present $(sha $ECONF)"; cp -p $ECONF $EBAK; fi
  {
    print "stage s10-engine"
    print "mac $MAC"
    print "$prior"
    print "model $EMODEL $ESNAP"
  } > $EMAN
  T=$(mktemp $CONF_DIR/.engine-s10.XXXXXX)
  { [[ -f $ECONF ]] && grep -v '^engine_cmd=' $ECONF; print "engine_cmd=$ENG/run-engine.sh"; } > $T || true
  chmod 644 $T
  mv $T $ECONF
  print "conf $ECONF $(sha $ECONF)" >> $EMAN
  print "complete" >> $EMAN
  trap - INT TERM HUP
  print "installed: the S10 engine is on $MAC; engine_cmd=$ENG/run-engine.sh in $ECONF"
}

do_undo_engine() {
  preflight
  if [[ ! -e $ENG ]]; then print "the S10 engine is not installed on $MAC: nothing changed"; return 0; fi
  local want prior="" pid t
  if [[ -f $EMAN ]] && grep -q "^conf " $EMAN; then
    want=$(awk '$1 == "conf" {print $3}' $EMAN)
    [[ -f $ECONF && $(sha $ECONF) == $want ]] || die "$ECONF was edited after the engine install, so the undo could not be byte-exact: nothing changed" 5
    prior=$(grep "^prior " $EMAN)
    if [[ $prior == "prior present "* ]]; then [[ -f $EBAK && $(sha $EBAK) == ${prior##* } ]] || die "the backup $EBAK is missing or differs: nothing changed" 5; fi
  elif [[ -f $EMAN ]]; then
    prior=$(grep -m1 "^prior " $EMAN || true)
    if [[ $prior == "prior present "* ]]; then [[ -f $EBAK && $(sha $EBAK) == ${prior##* } ]] || die "the backup $EBAK is missing or differs: nothing changed" 5; fi
  fi
  [[ -f $EMAN ]] && grep -qx complete $EMAN || print "  (an interrupted install: no completion record; the partial folder is removed)"
  pid=$(eng_pid)
  print "Undo the SwarmHUD S10 engine install on $MAC: remove $ENG"
  if [[ -n $pid ]] && ps -o command= -p $pid 2>/dev/null | grep -qF $ENG; then print "  and stop the S10 engine (pid $pid) on 127.0.0.1:$EPORT"; else pid=""; fi
  if [[ $prior == "prior present "* ]]; then print "  and put the earlier $ECONF back byte-exact"; elif [[ -n $prior ]]; then print "  and remove $ECONF (there was none before)"; fi
  approve "undo engine on $MAC"
  if [[ -n $pid ]]; then
    kill -TERM $pid 2>/dev/null || true
    for _ in {1..50}; do kill -0 $pid 2>/dev/null || break; sleep 0.1; done
    kill -0 $pid 2>/dev/null && kill -KILL $pid 2>/dev/null || true
  fi
  if [[ $prior == "prior present "* ]]; then rm -f $ECONF; cp -p $EBAK $ECONF; elif [[ -n $prior ]]; then rm -f $ECONF; fi
  for t in $CONF_DIR/.engine-s10.??????(N); do rm -f $t; done
  rm -rf $ENG
  print "undone: $MAC has no S10 engine; $ECONF is as before the install"
}

# Consolidated AlphaPro fleet orchestrator (Pass 10):
# Drives AlphaPro (local), AirHub (SSH), and AirClient (SSH) from one block run on AlphaPro.
FLEET_HELPER=""
if [[ -n ${SWARMHUD_S10_FLEET_SSH_HELPER:-} && ( $HOME == */tmp/s8fleet_fx/home-* || $HOME == */tmp/p8cfc/tmp/s8fleet_fx/home-* ) ]]; then
  FLEET_HELPER=$SWARMHUD_S10_FLEET_SSH_HELPER
fi

fleet_remote_stage() {
  local target=$1 rdir=$2 need_payload=$3 need_bundle=$4
  if [[ -n $FLEET_HELPER ]]; then return 0; fi
  local h=$(rhost $target)
  local -a scpc=(scp -q -B -o ConnectTimeout=10)
  if [[ -f $KEYF ]]; then scpc+=(-i $KEYF -o IdentitiesOnly=yes); fi
  $SSHC "$h" "rm -rf $rdir && mkdir -p $rdir" < /dev/null || die "STOP: SSH to $target ($h) failed" 5
  $scpc $SCRIPT_SELF "$h:$rdir/swarmhud-fleet-s10.zsh" < /dev/null || die "STOP: scp script to $target failed" 5
  if [[ $need_payload == 1 ]]; then
    $scpc $PAYLOAD "$h:$rdir/swarmhud-s10-payload.tgz" < /dev/null || die "STOP: scp payload to $target failed" 5
  fi
  if [[ $need_bundle == 1 ]]; then
    $scpc $ARG4 "$h:$rdir/s10-engine-bundle.sha256" < /dev/null || die "STOP: scp engine manifest to $target failed" 5
  fi
}

fleet_remote_cleanup() {
  local rdir=$1 m h
  if [[ -n $FLEET_HELPER ]]; then return 0; fi
  local -a rems=(AirHub AirClient)
  if [[ $MAC == AirClient ]]; then rems=(AlphaPro AirHub); elif [[ $MAC == AirHub ]]; then rems=(AlphaPro AirClient); fi
  for m in ${rems[@]}; do
    h=$(rhost $m)
    $SSHC "$h" "rm -rf $rdir" < /dev/null > /dev/null 2>&1 || true
  done
}

fleet_remote_cat() {
  local target=$1 rpath=$2
  if [[ -n $FLEET_HELPER ]]; then
    cat "$rpath" && rm -f "$rpath"
    return $?
  fi
  local h=$(rhost $target)
  $SSHC "$h" "cat $rpath && rm -f $rpath" < /dev/null
}

fleet_remote_run() {
  local target=$1 tty_mode=$2 kc_unlock=$3 rdir=$4 sub=$5 arg1=${6:-} extra_env=${7:-}
  if [[ -n $FLEET_HELPER ]]; then
    env SWARMHUD_S10_AUTO_YES=1 ${=extra_env} $FLEET_HELPER $target $sub ${arg1:+$arg1}
    return $?
  fi
  local h=$(rhost $target)
  local -a cmd=(ssh -o ConnectTimeout=10)
  if [[ -f $KEYF ]]; then cmd+=(-i $KEYF -o IdentitiesOnly=yes); fi
  if [[ $tty_mode == tty ]]; then cmd+=(-tt); else cmd+=(-o BatchMode=yes); fi
  local remote_cmd="SWARMHUD_S10_AUTO_YES=1 ${extra_env} /bin/zsh -f $rdir/swarmhud-fleet-s10.zsh $sub $target"
  if [[ -n $arg1 ]]; then remote_cmd+=" $arg1"; fi
  if [[ $kc_unlock == 1 ]]; then
    print "  ($target: enter login password if prompted to unlock Keychain)"
    remote_cmd="security unlock-keychain ~/Library/Keychains/login.keychain-db && $remote_cmd"
  fi
  if [[ $tty_mode == tty ]]; then
    $cmd "$h" "$remote_cmd"
  else
    $cmd "$h" "$remote_cmd" < /dev/null
  fi
}

do_fleet_install() {
  [[ $MAC == AlphaPro || $MAC == AirHub || $MAC == AirClient ]] || die "fleet-install must run on AlphaPro, AirHub, or AirClient (not $MAC): nothing changed" 2
  preflight
  [[ -n $PAYLOAD && -f $PAYLOAD ]] || die "payload '$PAYLOAD' not found: nothing changed" 2
  [[ -n $ARG4 && -f $ARG4 ]] || die "engine bundle manifest '$ARG4' not found: nothing changed" 2
  print "SwarmHUD S10 full fleet install (driven from $MAC)"
  print "  1. Upgrade S9 -> S10 + firewall rule on AlphaPro (local), AirHub (SSH), AirClient (SSH)"
  print "     (sudo password prompted on each Mac when firewall is on)"
  print "  2. Provision P-256 sealed fleet keys on all 3 Macs (login password prompted on AirHub/AirClient to unlock Keychain)"
  print "  3. Install offline S3 MLX engine (~3.0 GB from BotMachine) on AlphaPro, AirHub, and AirClient (no sudo)"
  print "  4. Optional: enable S10 remote management on AirClient (asks after step 3)"
  print "  undo: paste the single Undo SwarmHUD S10 fleet block on AlphaPro"
  approve "full S10 fleet install on AlphaPro, AirHub, and AirClient"

  local rdir="/tmp/swarmhud-s10-rem.$$"
  trap "fleet_remote_cleanup '$rdir'" EXIT
  local -a iremotes=(AirHub AirClient)
  if [[ $MAC == AirClient ]]; then iremotes=(AlphaPro AirHub); elif [[ $MAC == AirHub ]]; then iremotes=(AlphaPro AirClient); fi
  local im
  for im in ${iremotes[@]}; do
    fleet_remote_stage $im "$rdir" 1 1
  done

  print ""
  print "=== [1/4] Upgrade S9 -> S10 ==="
  for im in AlphaPro AirHub AirClient; do
    if [[ $im == $MAC ]]; then
      print -- "--- $im (local) ---"
      fleet_run_target $im tty 0 "$rdir" upgrade "$PAYLOAD"
    else
      print -- "--- $im (SSH) ---"
      fleet_run_target $im tty 0 "$rdir" upgrade "$rdir/swarmhud-s10-payload.tgz"
    fi
  done

  print ""
  print "=== [2/4] Provision S10 fleet keys (P-256 sealed) ==="
  print -- "--- AirHub step 1 (prepare) ---"
  fleet_run_target AirHub tty 1 "$rdir" provision
  print -- "--- AirClient step 1 (prepare) ---"
  fleet_run_target AirClient tty 1 "$rdir" provision
  print -- "--- AlphaPro (seal) ---"
  fleet_run_target AlphaPro tty 1 "$rdir" provision
  print -- "--- AirHub step 2 (finish) ---"
  fleet_run_target AirHub tty 1 "$rdir" provision
  print -- "--- AirClient step 2 (finish) ---"
  fleet_run_target AirClient tty 1 "$rdir" provision

  print ""
  print "=== [3/4] Install S10 offline MLX engine on all 3 Macs (AlphaPro, AirHub, AirClient) ==="
  for im in AlphaPro AirHub AirClient; do
    if [[ $im == $MAC ]]; then
      print -- "--- $im (local) ---"
      fleet_run_target $im batch 0 "$rdir" install-engine "$ARG4"
    else
      print -- "--- $im (SSH) ---"
      fleet_run_target $im batch 0 "$rdir" install-engine "$rdir/s10-engine-bundle.sha256"
    fi
  done

  print ""
  print "=== [4/4] Optional: Enable S10 remote management on AirClient ==="
  local ans="" log_ans="" logs="false"
  print -n "Enable S10 remote management (remote_admin=manage) on AirClient? [y/n] "
  IFS= read -r ans || ans=""
  if [[ $ans == y || $ans == Y ]]; then
    print -n "Also share a short redacted log tail with enrolled nodes? [y/n] "
    IFS= read -r log_ans || log_ans=""
    if [[ $log_ans == y || $log_ans == Y ]]; then logs="true"; fi
    if [[ $MAC == AirClient ]]; then
      SWARMHUD_S10_AUTO_YES=1 SWARMHUD_S10_LOG_SHARING=$logs /bin/zsh -f $SCRIPT_SELF enable AirClient
    else
      fleet_remote_run AirClient batch 0 "$rdir" enable "" "SWARMHUD_S10_LOG_SHARING=$logs"
    fi
  else
    print "skipped: AirClient stays remote_admin=read (default)"
  fi

  fleet_remote_cleanup "$rdir"
  trap - EXIT
  print ""
  print "DONE: SwarmHUD S10 is installed and provisioned across AlphaPro, AirHub, and AirClient (local MLX engine on all 3 Macs)."
  print "try: swarmhud fleet status"
}

do_fleet_undo() {
  [[ $MAC == AlphaPro || $MAC == AirHub || $MAC == AirClient ]] || die "fleet-undo must run on AlphaPro, AirHub, or AirClient (not $MAC): nothing changed" 2
  preflight
  print "Undo SwarmHUD S10 across the entire fleet (driven from $MAC)"
  print "  Reverses in exact order back to S9 on AlphaPro, AirHub, and AirClient:"
  print "  1. Remove S10 engine on AirClient (if installed)"
  print "  2. Disable S10 remote management on AirClient, AirHub, AlphaPro (if enabled)"
  print "  3. Undo S10 provisioning on AirClient, AirHub, AlphaPro (unlocks Keychain over SSH)"
  print "  4. Undo S10 -> S9 + restore firewall rules on AirClient, AirHub, AlphaPro (asks sudo password)"
  approve "full S10 fleet undo back to S9 on AlphaPro, AirHub, and AirClient"

  local rdir="/tmp/swarmhud-s10-rem.$$"
  trap "fleet_remote_cleanup '$rdir'" EXIT
  local -a uremotes=(AirHub AirClient)
  if [[ $MAC == AirClient ]]; then uremotes=(AlphaPro AirHub); elif [[ $MAC == AirHub ]]; then uremotes=(AlphaPro AirClient); fi
  local um
  for um in ${uremotes[@]}; do fleet_remote_stage $um "$rdir" 0 0; done

  print ""
  print "=== [1/4] Undo S10 engine ==="
  for um in AirClient AirHub AlphaPro; do fleet_run_target $um batch 0 "$rdir" undo-engine; done

  print ""
  print "=== [2/4] Undo S10 remote management ==="
  for um in AirClient AirHub AlphaPro; do fleet_run_target $um batch 0 "$rdir" undo; done

  print ""
  print "=== [3/4] Undo S10 provisioning ==="
  for um in AirClient AirHub AlphaPro; do fleet_run_target $um tty 1 "$rdir" undo-provision; done

  print ""
  print "=== [4/4] Undo S10 -> S9 ==="
  for um in AirClient AirHub AlphaPro; do fleet_run_target $um tty 0 "$rdir" undo-s10; done

  fleet_remote_cleanup "$rdir"
  trap - EXIT
  print ""
  print "DONE: AlphaPro, AirHub, and AirClient are all back to SwarmHUD S9."
}


stop_s10_serve() {
  local pids i
  pids=$(pgrep -f "$NODE10 serve" 2>/dev/null || true)
  if [[ -n $pids ]]; then
    pkill -TERM -f "$NODE10 serve" 2>/dev/null || true
    for i in 1 2 3 4 5 6 7 8 9 10; do
      pgrep -f "$NODE10 serve" >/dev/null 2>&1 || break
      sleep 0.2
    done
  fi
}

kc_unlock_local() {
  if [[ -n ${SWARMHUD_S10_KEYCHAIN:-} ]]; then return 0; fi
  local kc="$HOME/Library/Keychains/login.keychain-db"
  if ! /usr/bin/security show-keychain-info "$kc" >/dev/null 2>&1; then
    print "  ($MAC: enter login password to unlock Keychain)"
    /usr/bin/security unlock-keychain "$kc" || die "STOP: could not unlock $kc on $MAC" 8
  fi
}

kc_delete_s10_items() {
  local kc=${SWARMHUD_S10_KEYCHAIN:-$HOME/Library/Keychains/login.keychain-db}
  local rc=0
  /usr/bin/security delete-generic-password -s org.swarmhud.swarm.1 -a s10-remote "$kc" >/dev/null 2>&1 || rc=$?
  [[ $rc == 0 || $rc == 44 ]] || die "STOP: security delete-generic-password (fleet key) failed on $MAC (rc=$rc)" 8
  rc=0
  /usr/bin/security delete-generic-password -s org.swarmhud.s10.wrap -a p256-wrap "$kc" >/dev/null 2>&1 || rc=$?
  [[ $rc == 0 || $rc == 44 ]] || die "STOP: security delete-generic-password (wrap key) failed on $MAC (rc=$rc)" 8
}

do_reprovision_clean() {
  preflight
  kc_unlock_local
  kc_delete_s10_items
  rm -f $CONF_DIR/s10-sealed-key.bin $CONF_DIR/s10-wrap.pub $CONF_DIR/s10-self-peers.txt $CONF_DIR/s10-live-state.json $PEERS
  rm -rf $PV
  print "REPROVISION-CLEAN $MAC ok (old Keychain items removed via security delete-generic-password)"
}

do_key_verify() {
  preflight
  [[ -x $NODE10 ]] || die "swarmhud-s10-net not installed at $NODE10" 3
  local st mac line
  st=$($NODE10 key-status) || die "key-status failed on $MAC" 8
  [[ $st == *"present=yes valid=yes"* ]] || die "key-status not valid on $MAC: $st" 8
  mac=$(printf 's10-p12-verify' | $NODE10 key-mac) || die "key-mac failed on $MAC" 8
  line="$MAC $st $mac"
  print "$line"
  if [[ -n $PAYLOAD ]]; then print -r -- "$line" > $PAYLOAD; fi
}

do_update_node() {
  preflight
  [[ -d $B10/bin && -f $M10 ]] || die "SwarmHUD S10 is not installed on $MAC (run fleet-install or upgrade first): nothing changed" 3
  [[ -f $S9NODE ]] || die "S9 node binary $S9NODE is missing: nothing changed" 3
  [[ -n $PAYLOAD && -f $PAYLOAD ]] || die "payload '$PAYLOAD' not found: nothing changed" 2
  fw_read
  local st P b want_id prior=off
  st=$(mktemp -d /tmp/swarmhud-s10-stage.XXXXXX)
  trap "rm -rf '$st'" EXIT
  tar -xzf $PAYLOAD -C $st 2>/dev/null || die "could not unpack $PAYLOAD: nothing changed" 5
  P=$st/swarmhud-s10
  [[ -f $P/SHA256SUMS ]] && ( cd $P && shasum -a 256 -c -s SHA256SUMS ) || die "payload binaries do not match its SHA256SUMS: nothing changed" 5
  for b in swarmhud swarmhud-s10-net swarmhud-s8-net; do
    [[ -f $P/bin/$b ]] || die "payload has no bin/$b: nothing changed" 5
    want_id=$IDENT
    if [[ $b == swarmhud-s8-net ]]; then want_id=$IDENT_S9; fi
    CS=$(/usr/bin/codesign -dv $P/bin/$b 2>&1) || true
    [[ $'\n'$CS$'\n' == *$'\nIdentifier='$want_id$'\n'* ]] || die "payload bin/$b is not signed as $want_id: nothing changed" 5
    codesign --verify $P/bin/$b 2>/dev/null || die "payload bin/$b fails codesign --verify: nothing changed" 5
  done
  [[ $(sha $P/bin/swarmhud-s8-net) == $(sha $S9NODE) ]] || die "the payload's swarmhud-s8-net differs from the installed S9 one: nothing changed" 5
  if [[ $FW == on ]]; then fw_rule $NODE10; prior=$RULE; fi
  print "SwarmHUD S10 binary update on $MAC"
  print "  will update:  $B10/bin/swarmhud and $B10/bin/swarmhud-s10-net (signed $IDENT)"
  print "  kept as is:   S9 install, MLX engine, engine-s10.conf, remote-admin-s10.conf"
  if [[ $FW == on ]]; then print "  firewall:     on; will refresh rule for $NODE10 (now: $prior; asks for sudo password) and verify S9 rule stays allowed"
  else print "  firewall:     off; no rule change"; fi
  approve "update S10 binaries on $MAC"

  # S10 pass 15: if the optional LaunchAgent is installed, boot it out BEFORE the binary swap and keep it
  # booted out until the fleet key is re-provisioned (fleet-update runs autostart-resume after step 3), so
  # swarmhud-s10-net serve never starts on the new CDHash before the fresh Keychain key exists.
  local had_la=0 LA_MARK=$B10/.prev-update-launchagent
  if [[ -f $LA_PLIST ]]; then
    had_la=1
    la_cmd bootout "gui/$(id -u)" "$LA_PLIST" >/dev/null 2>&1 || true
    print "  LaunchAgent $LA_LABEL: booted out before the binary swap (restarted after key re-provisioning)"
  fi
  stop_s10_serve
  local BK=$B10/.prev-update
  rm -rf $BK
  mkdir -p $BK/bin 2>/dev/null || die "could not create backup dir $BK: nothing changed" 8
  chmod 700 $BK
  cp -pL $B10/bin/swarmhud $B10/bin/swarmhud-s10-net $BK/bin/ || { rm -rf $BK; die "could not back up S10 binaries: nothing changed" 8; }
  cp -p $B10/SHA256SUMS $BK/SHA256SUMS || { rm -rf $BK; die "could not back up SHA256SUMS: nothing changed" 8; }
  cp -p $M10 $BK/.install-manifest || { rm -rf $BK; die "could not back up manifest: nothing changed" 8; }
  if [[ -f $CONF_DIR/fleet-s10-peers.txt ]]; then cp -p $CONF_DIR/fleet-s10-peers.txt $BK/fleet-s10-peers.txt; fi

  local swok=1 swerr=""
  if [[ -n ${SWARMHUD_S10_FORCE_UPDATE_FAIL:-} && ${SWARMHUD_S10_FORCE_UPDATE_FAIL} == $MAC ]]; then
    swok=0; swerr="forced failure on $MAC (test)"
  fi
  if [[ $swok == 1 ]]; then
    cp -p $P/bin/swarmhud $B10/bin/swarmhud.new 2>/dev/null && cp -p $P/bin/swarmhud-s10-net $B10/bin/swarmhud-s10-net.new 2>/dev/null || { swok=0; swerr="copy new binaries failed"; }
  fi
  if [[ $swok == 1 ]]; then
    mv $B10/bin/swarmhud.new $B10/bin/swarmhud 2>/dev/null && mv $B10/bin/swarmhud-s10-net.new $B10/bin/swarmhud-s10-net 2>/dev/null || { swok=0; swerr="atomic rename failed"; }
  fi
  if [[ $swok == 1 ]]; then
    ( cd $B10 && shasum -a 256 bin/swarmhud bin/swarmhud-s10-net > SHA256SUMS ) || { swok=0; swerr="SHA256SUMS update failed"; }
  fi
  if [[ $swok == 1 && ( $had_la == 1 || -d $LA_APP ) ]]; then
    rm -f "$LA_PRE_BIN"
    la_build_app_bundle || { swok=0; swerr="SwarmHUDNode.app bundle build/sign failed"; }
    if [[ $swok == 1 && $had_la == 1 ]]; then
      la_write_plist || { swok=0; swerr="LaunchAgent plist refresh failed"; }
    fi
  fi
  if [[ $swok == 1 ]]; then
    codesign --verify $B10/bin/swarmhud 2>/dev/null && codesign --verify $B10/bin/swarmhud-s10-net 2>/dev/null || { swok=0; swerr="installed binary failed codesign --verify"; }
  fi
  rm -rf $st; trap - EXIT

  if [[ $swok == 1 && $FW == on ]]; then
    local fw_target=$NODE10
    if [[ -d $LA_APP && -x $LA_APP_BIN ]]; then fw_target=$LA_APP_BIN; fi
    fw_rule $NODE10
    if [[ $RULE != none ]]; then sudo $SFW --remove $NODE10 || { swok=0; swerr="firewall --remove stale rule failed"; }; fi
    if [[ $swok == 1 && $fw_target != $NODE10 ]]; then
      fw_rule $fw_target
      if [[ $RULE != none ]]; then sudo $SFW --remove $fw_target || true; fi
    fi
    if [[ $swok == 1 ]]; then sudo $SFW --add $NODE10 || { swok=0; swerr="firewall --add failed"; }; fi
    if [[ $swok == 1 ]]; then sudo $SFW --unblockapp $NODE10 || { swok=0; swerr="firewall --unblockapp failed"; }; fi
    if [[ $swok == 1 && $fw_target != $NODE10 ]]; then
      sudo $SFW --add $fw_target >/dev/null 2>&1 || true
      sudo $SFW --unblockapp $fw_target >/dev/null 2>&1 || true
    fi
    if [[ $swok == 1 ]]; then
      fw_same
      fw_rule $NODE10
      if [[ $RULE != allowed ]]; then swok=0; swerr="rule for $NODE10 is '$RULE' after update"; fi
    fi
    if [[ $swok == 1 ]]; then
      fw_rule $S9NODE
      if [[ $RULE != allowed ]]; then swok=0; swerr="S9 rule for $S9NODE changed to '$RULE'"; fi
    fi
  fi

  if [[ $swok == 0 ]]; then
    print -u2 "swarmhud-fleet-s10: update failed on $MAC ($swerr); rolling back byte-exact"
    rm -f $B10/bin/swarmhud.new $B10/bin/swarmhud-s10-net.new
    cp -p $BK/bin/swarmhud $B10/bin/swarmhud 2>/dev/null || true
    rm -f $B10/bin/swarmhud-s10-net
    cp -p $BK/bin/swarmhud-s10-net $B10/bin/swarmhud-s10-net 2>/dev/null || true
    if [[ ( $had_la == 1 && -f $LA_PLIST ) || -d $LA_APP ]]; then rm -f "$LA_PRE_BIN"; la_build_app_bundle 2>/dev/null || true; if [[ -f $LA_PLIST ]]; then la_write_plist 2>/dev/null || true; fi; fi
    cp -p $BK/SHA256SUMS $B10/SHA256SUMS 2>/dev/null || true
    cp -p $BK/.install-manifest $M10 2>/dev/null || true
    if [[ -f $BK/fleet-s10-peers.txt ]]; then cp -p $BK/fleet-s10-peers.txt $CONF_DIR/fleet-s10-peers.txt 2>/dev/null || true; fi
    if [[ $FW == on ]]; then fw_restore $prior 2>/dev/null || true; fi
    rm -rf $BK
    if [[ $had_la == 1 && -f $LA_PLIST ]]; then la_resume; fi
    die "update failed on $MAC ($swerr): rolled back byte-exact" 8
  fi
  rm -f $LA_MARK
  if [[ $had_la == 1 ]]; then
    mkdir -p $B10 && : > $LA_MARK
    print "  LaunchAgent $LA_LABEL: left booted out until the fleet key is re-provisioned"
  fi
  print "DONE: $MAC updated to new S10 binaries (firewall=$FW, S9/engine/conf untouched)"
}

do_undo_update_node() {
  preflight
  fw_read
  local BK=$B10/.prev-update
  [[ -d $BK/bin && -f $BK/SHA256SUMS ]] || die "no S10 update backup found at $BK on $MAC: nothing changed" 3
  print "Undo SwarmHUD S10 update on $MAC"
  print "  will restore: previous $B10/bin/swarmhud, $B10/bin/swarmhud-s10-net, SHA256SUMS, and fleet-s10-peers.txt (if backed up)"
  print "  kept as is:   S9 install, MLX engine, engine-s10.conf, remote-admin-s10.conf"
  approve "undo S10 update on $MAC"
  if [[ -f $LA_PLIST ]]; then
    la_cmd bootout "gui/$(id -u)" "$LA_PLIST" >/dev/null 2>&1 || true
    mkdir -p $B10 && : > $B10/.prev-update-launchagent
  fi
  stop_s10_serve
  cp -p $BK/bin/swarmhud $B10/bin/swarmhud || die "could not restore swarmhud on $MAC" 8
  rm -f $B10/bin/swarmhud-s10-net
  cp -p $BK/bin/swarmhud-s10-net $B10/bin/swarmhud-s10-net || die "could not restore swarmhud-s10-net on $MAC" 8
  # Pass 16: the backup is a dereferenced copy (cp -pL); when SwarmHUDNode.app existed before the update that copy
  # carries the bundle signature (bound Info.plist) and is invalid as a standalone file, so rebuild the app bundle
  # and re-link bin/swarmhud-s10-net to it (same CDHash as before the update) whenever the app exists.
  if [[ -f $LA_PLIST || -d $LA_APP ]]; then rm -f "$LA_PRE_BIN"; la_build_app_bundle; if [[ -f $LA_PLIST ]]; then la_write_plist; fi; fi
  cp -p $BK/SHA256SUMS $B10/SHA256SUMS || die "could not restore SHA256SUMS on $MAC" 8
  if [[ -f $BK/.install-manifest ]]; then cp -p $BK/.install-manifest $M10; fi
  if [[ -f $BK/fleet-s10-peers.txt ]]; then cp -p $BK/fleet-s10-peers.txt $CONF_DIR/fleet-s10-peers.txt; fi
  rm -rf $BK
  if [[ $FW == on ]]; then
    fw_rule $NODE10
    if [[ $RULE != none ]]; then sudo $SFW --remove $NODE10 || die "firewall --remove failed during undo-update on $MAC" 8; fi
    sudo $SFW --add $NODE10 || die "firewall --add failed during undo-update on $MAC" 8
    sudo $SFW --unblockapp $NODE10 || die "firewall --unblockapp failed during undo-update on $MAC" 8
    fw_same
    fw_rule $NODE10
    [[ $RULE == allowed ]] || die "S10 firewall rule is '$RULE' after undo-update on $MAC" 8
    fw_rule $S9NODE
    [[ $RULE == allowed ]] || die "S9 firewall rule is '$RULE' after undo-update on $MAC" 8
  fi
  print "DONE: $MAC rolled back to pre-update S10 binaries and peer table"
}

do_peers_self_line() {
  preflight
  [[ -x $NODE10 ]] || die "swarmhud-s10-net not installed at $NODE10" 3
  $NODE10 peers-self
}

do_peers_apply() {
  preflight
  [[ -x $NODE10 ]] || die "swarmhud-s10-net not installed at $NODE10" 3
  [[ -n $PAYLOAD && -f $PAYLOAD ]] || die "peers file '$PAYLOAD' not found" 2
  if [[ -n ${SWARMHUD_S10_FORCE_PEERS_FAIL:-} && ${SWARMHUD_S10_FORCE_PEERS_FAIL} == $MAC ]]; then
    die "forced peers-apply failure on $MAC (test)" 8
  fi
  $NODE10 peers-write --force < $PAYLOAD
}

fleet_remote_put_file() {
  local target=$1 src=$2 dst=$3
  if [[ -n $FLEET_HELPER ]]; then return 0; fi
  local h=$(rhost $target)
  local -a scpc=(scp -q -B -o ConnectTimeout=10)
  if [[ -f $KEYF ]]; then scpc+=(-i $KEYF -o IdentitiesOnly=yes); fi
  $scpc $src "$h:$dst" < /dev/null || die "STOP: scp $src to $target failed" 5
}

fleet_run_target() {
  local target=$1 tty_mode=$2 kc_unlock=$3 rdir=$4 sub=$5 arg1=${6:-}
  if [[ $target == $MAC ]]; then
    if [[ $kc_unlock == 1 ]]; then kc_unlock_local; fi
    SWARMHUD_S10_AUTO_YES=1 /bin/zsh -f $SCRIPT_SELF $sub $target ${arg1:+$arg1}
  else
    fleet_remote_run $target $tty_mode $kc_unlock "$rdir" $sub "$arg1"
  fi
}

do_fleet_update() {
  [[ $MAC == AlphaPro || $MAC == AirHub || $MAC == AirClient ]] || die "fleet-update must run on AlphaPro, AirHub, or AirClient (not $MAC): nothing changed" 2
  preflight
  [[ -n $PAYLOAD && -f $PAYLOAD ]] || die "payload '$PAYLOAD' not found: nothing changed" 2
  local -a remotes=(AirHub AirClient)
  if [[ $MAC == AirClient ]]; then remotes=(AlphaPro AirHub); elif [[ $MAC == AirHub ]]; then remotes=(AlphaPro AirClient); fi
  print "SwarmHUD S10 in-place fleet update (driven from $MAC)"
  print "  1. Stop running swarmhud-s10-net serve, replace swarmhud + swarmhud-s10-net (SHA + codesign $IDENT),"
  print "     and refresh S10 firewall rule (S9 rule kept) on $MAC (local), ${remotes[1]} (SSH), and ${remotes[2]} (SSH)"
  print "  2. Clean old Keychain fleet-key items (via security delete-generic-password) and re-provision fresh"
  print "     P-256 ECIES sealed fleet keys + live TB4/ETH/Wi-Fi fleet-s10-peers.txt under the NEW binary CDHashes"
  print "  3. Verify key-status + matching key-mac on all 3 Macs (unpiped TTY, zero -25293)"
  print "  4. Untouched: S9 install, 3.0 GB MLX engine, engine-s10.conf, remote-admin-s10.conf"
  print "  5. Rollback: failure during binary/firewall step rolls back all updated Macs byte-exact"
  print "  undo: paste the Undo SwarmHUD S10 fleet update on $MAC block"
  approve "in-place S10 update + Keychain re-provision across AlphaPro, AirHub, and AirClient (from $MAC)"

  local rdir="/tmp/swarmhud-s10-upd.$$"
  local kvdir=$(mktemp -d /tmp/swarmhud-s10-kv.XXXXXX)
  trap "rm -rf '$kvdir'; fleet_remote_cleanup '$rdir'" EXIT
  fleet_remote_stage ${remotes[1]} "$rdir" 1 0
  fleet_remote_stage ${remotes[2]} "$rdir" 1 0

  local -a done_macs=()
  rollback_all() {
    local m
    print -u2 "swarmhud-fleet-s10: rolling back updated Macs byte-exact: ${done_macs[*]}"
    for m in ${(Oa)done_macs}; do
      fleet_run_target $m tty 0 "$rdir" undo-update-node || true
      fleet_run_target $m batch 0 "$rdir" autostart-resume || true
    done
  }

  local rpay="$rdir/swarmhud-s10-payload.tgz"
  if [[ -n $FLEET_HELPER ]]; then rpay=$PAYLOAD; fi

  print ""
  print "=== [1/3] Update S10 binaries + refresh firewall ==="
  print -- "--- $MAC (local) ---"
  if ! fleet_run_target $MAC tty 0 "$rdir" update-node "$PAYLOAD"; then
    die "fleet-update failed on $MAC: nothing changed" 8
  fi
  done_macs+=($MAC)

  local rm_host
  for rm_host in ${remotes[@]}; do
    print -- "--- $rm_host (SSH) ---"
    if ! fleet_run_target $rm_host tty 0 "$rdir" update-node "$rpay"; then
      rollback_all
      die "fleet-update failed on $rm_host: all updated Macs rolled back byte-exact" 8
    fi
    done_macs+=($rm_host)
  done

  print ""
  print "=== [2/3] Re-provision fleet key (P-256 sealed) + refresh live fleet-s10-peers.txt ==="
  print -- "--- Clean old CDHash-bound Keychain items ---"
  fleet_run_target $MAC tty 1 "$rdir" reprovision-clean
  fleet_run_target ${remotes[1]} tty 1 "$rdir" reprovision-clean
  fleet_run_target ${remotes[2]} tty 1 "$rdir" reprovision-clean

  print -- "--- AirHub step 1 (prepare) ---"
  fleet_run_target AirHub tty 1 "$rdir" provision
  print -- "--- AirClient step 1 (prepare) ---"
  fleet_run_target AirClient tty 1 "$rdir" provision
  print -- "--- AlphaPro (seal + write refreshed peer table) ---"
  fleet_run_target AlphaPro tty 1 "$rdir" provision
  print -- "--- AirHub step 2 (finish) ---"
  fleet_run_target AirHub tty 1 "$rdir" provision
  print -- "--- AirClient step 2 (finish) ---"
  fleet_run_target AirClient tty 1 "$rdir" provision

  print ""
  print "=== [3/3] Verify Keychain read + matching fleet-key MAC on all 3 Macs ==="
  local m kvf v1="" v2="" v3="" m1 m2 m3 line
  for m in AlphaPro AirHub AirClient; do
    if [[ $m == $MAC || -n $FLEET_HELPER ]]; then
      kvf="$kvdir/kv-$m.txt"
    else
      kvf="$rdir/kv-$m.txt"
    fi
    fleet_run_target $m tty 1 "$rdir" key-verify "$kvf" || die "key-verify failed on $m" 8
    if [[ $m == $MAC ]]; then
      line=$(cat "$kvf" && rm -f "$kvf") || die "could not read key-verify output for $m" 8
    else
      line=$(fleet_remote_cat $m "$kvf") || die "could not read key-verify output for $m" 8
    fi
    case $m in
      AlphaPro) v1=$line ;;
      AirHub) v2=$line ;;
      AirClient) v3=$line ;;
    esac
  done
  m1=${v1##*KEY-MAC }; m2=${v2##*KEY-MAC }; m3=${v3##*KEY-MAC }
  [[ -n $m1 && $m1 == $m2 && $m1 == $m3 ]] || die "fleet key MAC mismatch across Macs (AlphaPro=$m1 AirHub=$m2 AirClient=$m3)" 8

  print ""
  print "Refreshed peer table:"
  cat $PEERS
  print ""
  la_resume_fleet "after key re-provisioning"
  print "DONE: SwarmHUD S10 fleet updated, firewall refreshed, and fleet key re-provisioned (3/3 MACs match)."
  print "Next: launch 'swarmhud' on each Mac and run 'swarmhud fleet status' to verify 3/3 signed nodes."
}

do_fleet_undo_update() {
  [[ $MAC == AlphaPro || $MAC == AirHub || $MAC == AirClient ]] || die "fleet-undo-update must run on AlphaPro, AirHub, or AirClient (not $MAC): nothing changed" 2
  preflight
  local -a remotes=(AirHub AirClient)
  if [[ $MAC == AirClient ]]; then remotes=(AlphaPro AirHub); elif [[ $MAC == AirHub ]]; then remotes=(AlphaPro AirClient); fi
  print "Undo SwarmHUD S10 in-place fleet update (driven from $MAC)"
  print "  1. Restores pre-update S10 binaries, S10 firewall rule, and fleet-s10-peers.txt on ${remotes[2]}, ${remotes[1]}, and $MAC"
  print "  2. Re-provisions the fleet key under the restored binaries' CDHashes so they read Keychain cleanly (zero -25293)"
  print "  Kept as is: S9 install, MLX engine, engine-s10.conf, remote-admin-s10.conf"
  approve "undo S10 update across AlphaPro, AirHub, and AirClient (from $MAC)"
  local rdir="/tmp/swarmhud-s10-unupd.$$"
  local saved_peers=$(mktemp /tmp/swarmhud-s10-rpeers.XXXXXX)
  trap "rm -f '$saved_peers'; fleet_remote_cleanup '$rdir'" EXIT
  fleet_remote_stage ${remotes[1]} "$rdir" 0 0
  fleet_remote_stage ${remotes[2]} "$rdir" 0 0

  print -- "--- ${remotes[2]} (SSH) ---"
  fleet_run_target ${remotes[2]} tty 0 "$rdir" undo-update-node
  print -- "--- ${remotes[1]} (SSH) ---"
  fleet_run_target ${remotes[1]} tty 0 "$rdir" undo-update-node
  print -- "--- $MAC (local) ---"
  fleet_run_target $MAC tty 0 "$rdir" undo-update-node

  if [[ -f $PEERS ]]; then cp -p $PEERS $saved_peers; fi

  print -- "--- Re-provision fleet key under restored binary CDHashes ---"
  fleet_run_target $MAC tty 1 "$rdir" reprovision-clean
  fleet_run_target ${remotes[1]} tty 1 "$rdir" reprovision-clean
  fleet_run_target ${remotes[2]} tty 1 "$rdir" reprovision-clean
  fleet_run_target AirHub tty 1 "$rdir" provision
  fleet_run_target AirClient tty 1 "$rdir" provision
  fleet_run_target AlphaPro tty 1 "$rdir" provision
  fleet_run_target AirHub tty 1 "$rdir" provision
  fleet_run_target AirClient tty 1 "$rdir" provision

  if [[ -s $saved_peers ]]; then
    local rpeers="$rdir/peers.txt"
    if [[ -n $FLEET_HELPER ]]; then rpeers=$saved_peers; fi
    fleet_run_target $MAC batch 0 "$rdir" peers-apply "$saved_peers"
    local rm_host
    for rm_host in ${remotes[@]}; do
      fleet_remote_put_file $rm_host "$saved_peers" "$rpeers"
      fleet_run_target $rm_host batch 0 "$rdir" peers-apply "$rpeers"
    done
  fi
  la_resume_fleet "after undo + key re-provisioning"
  print ""
  print "DONE: SwarmHUD S10 fleet update undone across AlphaPro, AirHub, and AirClient."
}

# ---------- S10 Pass 14: Optional per-user GUI LaunchAgent auto-start (com.davidrush.swarmhud.node) ----------
LA_LABEL=com.davidrush.swarmhud.node
LA_DIR=$HOME/Library/LaunchAgents
LA_PLIST=$LA_DIR/$LA_LABEL.plist
LA_LOGDIR=$HOME/.local/state/swarmhud-s10
LA_APP=$B10/SwarmHUDNode.app
LA_APP_BIN=$LA_APP/Contents/MacOS/swarmhud-s10-net
LA_APP_PLIST=$LA_APP/Contents/Info.plist
LA_PRE_BIN=$B10/.pre-autostart-s10-net

la_cdhash() {
  /usr/bin/codesign -dv --verbose=4 "$1" 2>&1 | sed -n 's/^CDHash=//p' | head -1
}

la_app_valid() {
  [[ -d $LA_APP && -f $LA_APP_PLIST && -x $LA_APP_BIN && -L $NODE10 ]] || return 1
  /usr/bin/plutil -lint "$LA_APP_PLIST" >/dev/null 2>&1 || return 1
  /usr/bin/codesign --verify --deep --strict "$LA_APP" >/dev/null 2>&1 || return 1
  local h1=$(la_cdhash "$LA_APP_BIN") h2=$(la_cdhash "$NODE10")
  [[ -n $h1 && $h1 == $h2 ]]
}

la_build_app_bundle() {
  local src=$NODE10
  if [[ -L $NODE10 && -f $LA_APP_BIN ]]; then src=$LA_APP_BIN; fi
  [[ -x $src ]] || die "swarmhud-s10-net not found at $src: nothing changed" 3
  if [[ ! -L $NODE10 && ! -f $LA_PRE_BIN ]]; then
    cp -p "$NODE10" "$LA_PRE_BIN" 2>/dev/null || true
  fi
  local stage="$B10/.SwarmHUDNode.app.tmp.$$"
  rm -rf "$stage"
  mkdir -p "$stage/Contents/MacOS" || die "could not create SwarmHUDNode.app stage on $MAC" 8
  cp -pL "$src" "$stage/Contents/MacOS/swarmhud-s10-net" || { rm -rf "$stage"; die "could not copy swarmhud-s10-net into SwarmHUDNode.app on $MAC" 8; }
  cat > "$stage/Contents/Info.plist" <<'APPPL'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleIdentifier</key>
  <string>com.davidrush.swarmhud.s10.node</string>
  <key>CFBundleName</key>
  <string>SwarmHUDNode</string>
  <key>CFBundleExecutable</key>
  <string>swarmhud-s10-net</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>1.0</string>
  <key>CFBundleVersion</key>
  <string>1</string>
  <key>LSUIElement</key>
  <true/>
  <key>LSBackgroundOnly</key>
  <true/>
  <key>NSLocalNetworkUsageDescription</key>
  <string>SwarmHUD uses the local network to exchange signed heartbeats and status with your enrolled Macs.</string>
</dict>
</plist>
APPPL
  chmod 644 "$stage/Contents/Info.plist"
  /usr/bin/plutil -lint "$stage/Contents/Info.plist" >/dev/null 2>&1 || { rm -rf "$stage"; die "SwarmHUDNode.app Info.plist failed plutil -lint on $MAC" 8; }
  /usr/bin/codesign --force --sign - --identifier "$IDENT" "$stage" >/dev/null 2>&1 || { rm -rf "$stage"; die "codesign failed on SwarmHUDNode.app on $MAC" 8; }
  /usr/bin/codesign --verify --deep --strict "$stage" >/dev/null 2>&1 || { rm -rf "$stage"; die "codesign --verify --deep --strict failed on SwarmHUDNode.app on $MAC" 8; }
  rm -rf "$LA_APP"
  mv "$stage" "$LA_APP" || { rm -rf "$stage"; die "could not install $LA_APP on $MAC" 8; }
  ln -sf "../SwarmHUDNode.app/Contents/MacOS/swarmhud-s10-net" "$NODE10" || die "could not link $NODE10 to $LA_APP_BIN on $MAC" 8
  /usr/bin/codesign --verify "$NODE10" >/dev/null 2>&1 || die "$NODE10 symlink failed codesign --verify on $MAC" 8
  local h1=$(la_cdhash "$LA_APP_BIN") h2=$(la_cdhash "$NODE10")
  [[ -n $h1 && $h1 == $h2 ]] || die "CDHash mismatch between $LA_APP_BIN ($h1) and $NODE10 ($h2)" 8
  ( cd "$B10" && shasum -a 256 bin/swarmhud bin/swarmhud-s10-net > SHA256SUMS ) 2>/dev/null || true
}

la_write_plist() {
  mkdir -p "$LA_DIR" "$LA_LOGDIR" || die "could not create LaunchAgents/state dirs on $MAC" 8
  local tmp="$LA_PLIST.tmp.$$"
  cat > "$tmp" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>$LA_LABEL</string>
  <key>ProgramArguments</key>
  <array>
    <string>$LA_APP_BIN</string>
    <string>serve</string>
  </array>
  <key>LimitLoadToSessionType</key>
  <string>Aqua</string>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <true/>
  <key>ThrottleInterval</key>
  <integer>5</integer>
  <key>StandardOutPath</key>
  <string>$LA_LOGDIR/launchd-node.out.log</string>
  <key>StandardErrorPath</key>
  <string>$LA_LOGDIR/launchd-node.err.log</string>
  <key>EnvironmentVariables</key>
  <dict>
    <key>HOME</key>
    <string>$HOME</string>
    <key>PATH</key>
    <string>$HOME/.local/bin:/opt/homebrew/bin:/usr/bin:/bin</string>
  </dict>
</dict>
</plist>
PLIST
  chmod 644 "$tmp"
  /usr/bin/plutil -lint "$tmp" >/dev/null 2>&1 || { rm -f "$tmp"; die "generated plist failed plutil -lint on $MAC: nothing changed" 8; }
  mv "$tmp" "$LA_PLIST" || { rm -f "$tmp"; die "could not install $LA_PLIST on $MAC" 8; }
}

la_cmd() {
  local lc=/bin/launchctl
  if [[ -n ${SWARMHUD_S10_LAUNCHCTL:-} && ( $HOME == */tmp/s8fleet_fx/home-* || $HOME == */tmp/p14la_fx/home-* ) ]]; then
    lc=$SWARMHUD_S10_LAUNCHCTL
  fi
  $lc "$@"
}

fleet_remotes_for() {
  case $1 in
    AlphaPro)  print "AirHub AirClient" ;;
    AirClient) print "AlphaPro AirHub" ;;
    AirHub)    print "AlphaPro AirClient" ;;
    *) die "unsupported driver Mac '$1'" 2 ;;
  esac
}

# S10 pass 15: restart the optional LaunchAgent (only if its plist exists and the update/undo marked it) AFTER the
# fleet key has been re-provisioned, so serve loads the NEW key under the NEW binary CDHash.
la_resume() {
  local uid=$(id -u)
  [[ -f $LA_PLIST ]] || return 0
  stop_s10_serve
  la_cmd bootout "gui/$uid" "$LA_PLIST" >/dev/null 2>&1 || true
  la_cmd bootstrap "gui/$uid" "$LA_PLIST" >/dev/null 2>&1 || true
  la_cmd kickstart -k "gui/$uid/$LA_LABEL" >/dev/null 2>&1 || true
}

do_autostart_resume() {
  local mark=$B10/.prev-update-launchagent
  if [[ -f $LA_PLIST && -f $mark ]]; then
    la_resume
    rm -f $mark
    if la_cmd print "gui/$(id -u)/$LA_LABEL" >/dev/null 2>&1; then
      print "AUTOSTART-RESUME $MAC label=$LA_LABEL loaded=yes"
    else
      print "AUTOSTART-RESUME $MAC label=$LA_LABEL loaded=no (run autostart-status $MAC)"
    fi
  else
    print "AUTOSTART-RESUME $MAC label=$LA_LABEL skipped (no LaunchAgent installed before the update)"
  fi
}

la_resume_fleet() {
  local m
  print ""
  print "=== LaunchAgent restart $1 (only on Macs where $LA_LABEL was installed) ==="
  for m in AlphaPro AirHub AirClient; do
    fleet_run_target $m batch 0 "$rdir" autostart-resume || true
  done
}

do_autostart_install() {
  preflight
  [[ -x $NODE10 ]] || die "SwarmHUD S10 is not installed at $NODE10: nothing changed" 3
  local cs
  cs=$(/usr/bin/codesign -dv $NODE10 2>&1) || true
  [[ $'\n'$cs$'\n' == *$'\nIdentifier='$IDENT$'\n'* ]] || die "$NODE10 is not signed as $IDENT: nothing changed" 5
  /usr/bin/codesign --verify $NODE10 2>/dev/null || die "$NODE10 fails codesign --verify: nothing changed" 5
  [[ -f $PEERS ]] || die "peer table $PEERS is missing (provision S10 first): nothing changed" 3
  if [[ -n ${SWARMHUD_S10_FORCE_AUTOSTART_FAIL:-} && ${SWARMHUD_S10_FORCE_AUTOSTART_FAIL} == $MAC ]]; then
    die "forced autostart-install failure on $MAC (test)" 8
  fi
  print "SwarmHUD S10 GUI LaunchAgent auto-start on $MAC"
  print "  plist:   $LA_PLIST (label $LA_LABEL, LimitLoadToSessionType=Aqua)"
  print "  runs:    $NODE10 serve (in your logged-in GUI session; no sudo, no binary/Keychain change)"
  print "  logs:    $LA_LOGDIR/launchd-node.{out,err}.log"
  approve "enable GUI LaunchAgent auto-start on $MAC"

  stop_s10_serve
  if ! la_app_valid; then
    la_build_app_bundle
  fi
  la_write_plist

  local uid=$(id -u)
  la_cmd bootout "gui/$uid" "$LA_PLIST" >/dev/null 2>&1 || true
  la_cmd bootstrap "gui/$uid" "$LA_PLIST" || { rm -f "$LA_PLIST"; die "launchctl bootstrap failed on $MAC (is a GUI user logged in?): plist removed" 8; }
  la_cmd kickstart -k "gui/$uid/$LA_LABEL" >/dev/null 2>&1 || true
  la_cmd print "gui/$uid/$LA_LABEL" >/dev/null 2>&1 || { la_cmd bootout "gui/$uid" "$LA_PLIST" >/dev/null 2>&1 || true; rm -f "$LA_PLIST"; die "launchctl print failed after bootstrap on $MAC: rolled back" 8; }
  print "DONE: $MAC LaunchAgent $LA_LABEL installed and loaded in gui/$uid"
}

do_autostart_status() {
  preflight
  local uid=$(id -u) plist_ok=no lint_ok=no loaded=no pid="-"
  if [[ -f $LA_PLIST ]]; then
    plist_ok=yes
    /usr/bin/plutil -lint "$LA_PLIST" >/dev/null 2>&1 && lint_ok=yes
  fi
  local out
  if out=$(la_cmd print "gui/$uid/$LA_LABEL" 2>/dev/null); then
    loaded=yes
    pid=$(print -r -- "$out" | sed -n 's/.*pid = \([0-9][0-9]*\).*/\1/p' | head -1)
    [[ -n $pid ]] || pid="-"
  fi
  print "AUTOSTART-STATUS $MAC label=$LA_LABEL plist=$plist_ok plutil=$lint_ok loaded=$loaded pid=$pid"
}

do_autostart_undo() {
  preflight
  local uid=$(id -u)
  print "Undo SwarmHUD S10 GUI LaunchAgent auto-start on $MAC"
  print "  will unload and remove: $LA_PLIST and $LA_LOGDIR/launchd-node.{out,err}.log"
  print "  kept as is:             S9, S10 binaries, Keychain keys, peer table, engine, confs"
  approve "remove GUI LaunchAgent auto-start on $MAC"
  la_cmd bootout "gui/$uid" "$LA_PLIST" >/dev/null 2>&1 || true
  rm -f "$LA_PLIST" "$LA_LOGDIR/launchd-node.out.log" "$LA_LOGDIR/launchd-node.err.log"
  rmdir "$LA_LOGDIR" 2>/dev/null || true
  print "DONE: $MAC LaunchAgent $LA_LABEL unloaded and removed (SwarmHUDNode.app kept intact for Keychain CDHash stability)"
}

do_fleet_autostart_install() {
  preflight
  local -a remotes=(${=$(fleet_remotes_for $MAC)})
  print "SwarmHUD S10 fleet GUI LaunchAgent auto-start (driven from $MAC)"
  print "  1. Installs ~/Library/LaunchAgents/$LA_LABEL.plist (Aqua, RunAtLoad, KeepAlive)"
  print "     on $MAC (local), ${remotes[1]} (SSH), and ${remotes[2]} (SSH) — no sudo, no binary/Keychain change"
  print "  2. Stops any manual swarmhud-s10-net serve, loads via launchctl bootstrap gui/<uid>, verifies status"
  print "  3. Rollback: if any Mac fails, already-installed Macs are unloaded and cleaned up automatically"
  print "  undo: paste the Undo SwarmHUD S10 Auto-Start block"
  approve "enable GUI LaunchAgent auto-start across AlphaPro, AirHub, and AirClient (from $MAC)"

  local rdir="/tmp/swarmhud-s10-la.$$"
  trap "fleet_remote_cleanup '$rdir'" EXIT
  fleet_remote_stage ${remotes[1]} "$rdir" 0 0
  fleet_remote_stage ${remotes[2]} "$rdir" 0 0

  local -a done_macs=()
  la_rollback() {
    local m
    print -u2 "swarmhud-fleet-s10: rolling back LaunchAgent on: ${done_macs[*]}"
    for m in ${(Oa)done_macs}; do
      fleet_run_target $m batch 0 "$rdir" autostart-undo || true
    done
  }

  local m
  for m in $MAC ${remotes[@]}; do
    print -- "--- $m ---"
    if ! fleet_run_target $m batch 0 "$rdir" autostart-install; then
      la_rollback
      die "fleet-autostart-install failed on $m: rolled back all Macs" 8
    fi
    done_macs+=($m)
  done

  print ""
  print "=== Fleet Auto-Start Status ==="
  for m in AlphaPro AirHub AirClient; do
    fleet_run_target $m batch 0 "$rdir" autostart-status
  done
  print ""
  print "DONE: SwarmHUD S10 GUI LaunchAgent auto-start enabled across AlphaPro, AirHub, and AirClient."
}

do_fleet_autostart_status() {
  preflight
  local -a remotes=(${=$(fleet_remotes_for $MAC)})
  local rdir="/tmp/swarmhud-s10-last.$$"
  trap "fleet_remote_cleanup '$rdir'" EXIT
  fleet_remote_stage ${remotes[1]} "$rdir" 0 0
  fleet_remote_stage ${remotes[2]} "$rdir" 0 0
  local m
  for m in AlphaPro AirHub AirClient; do
    fleet_run_target $m batch 0 "$rdir" autostart-status
  done
}

do_fleet_autostart_undo() {
  preflight
  local -a remotes=(${=$(fleet_remotes_for $MAC)})
  print "Undo SwarmHUD S10 fleet GUI LaunchAgent auto-start (driven from $MAC)"
  print "  Unloads and removes ~/Library/LaunchAgents/$LA_LABEL.plist across ${remotes[2]}, ${remotes[1]}, and $MAC"
  print "  Kept as is: S9, S10 binaries, Keychain keys, peer table, engine, confs"
  approve "remove GUI LaunchAgent auto-start across AlphaPro, AirHub, and AirClient (from $MAC)"
  local rdir="/tmp/swarmhud-s10-laun.$$"
  trap "fleet_remote_cleanup '$rdir'" EXIT
  fleet_remote_stage ${remotes[1]} "$rdir" 0 0
  fleet_remote_stage ${remotes[2]} "$rdir" 0 0
  local m
  for m in ${remotes[2]} ${remotes[1]} $MAC; do
    print -- "--- $m ---"
    fleet_run_target $m batch 0 "$rdir" autostart-undo
  done
  print ""
  print "DONE: SwarmHUD S10 GUI LaunchAgent auto-start removed across AlphaPro, AirHub, and AirClient."
}

case $MODE in
  status)
    if [[ -f $M10 ]]; then print "SwarmHUD on $MAC: S10 installed ($B10), swarmhud -> $(readlink $LINK 2>/dev/null || print missing)"
    elif [[ -f $S9MAN ]] && grep -qx "stage s9" $S9MAN; then print "SwarmHUD on $MAC: S9 installed (S10 not installed)"
    else print "SwarmHUD on $MAC: S9 not installed"; fi
    if [[ -f $MAN ]]; then print "S10 remote management on $MAC: remote_admin=$(conf_value remote_admin) log_sharing=$(conf_value log_sharing)"
    else print "S10 remote management on $MAC: not enabled (remote_admin=read, the default)"; fi
    if [[ -f $PVMAN ]]; then print "S10 provisioning on $MAC: $(grep -m1 ^phase= $PVMAN) (fleet key item + $PEERS)"; else print "S10 provisioning on $MAC: not done"; fi
    if [[ -f $EMAN ]] && grep -qx complete $EMAN; then print "S10 engine on $MAC: installed ($ENG, engine_cmd set)"; else print "S10 engine on $MAC: not installed"; fi
    ;;
  upgrade) do_upgrade ;;
  undo-s10) do_undo10 ;;
  enable) do_enable ;;
  undo) do_undo_rm ;;
  provision) do_provision ;;
  undo-provision) do_undo_pv ;;
  install-engine) do_install_engine ;;
  undo-engine) do_undo_engine ;;
  fleet-install) do_fleet_install ;;
  fleet-undo) do_fleet_undo ;;
  fleet-update) do_fleet_update ;;
  fleet-undo-update) do_fleet_undo_update ;;
  update-node) do_update_node ;;
  undo-update-node) do_undo_update_node ;;
  autostart-resume) do_autostart_resume ;;
  peers-self-line) do_peers_self_line ;;
  peers-apply) do_peers_apply ;;
  reprovision-clean) do_reprovision_clean ;;
  key-verify) do_key_verify ;;
  autostart-install) do_autostart_install ;;
  autostart-status) do_autostart_status ;;
  autostart-undo) do_autostart_undo ;;
  fleet-autostart-install) do_fleet_autostart_install ;;
  fleet-autostart-status) do_fleet_autostart_status ;;
  fleet-autostart-undo) do_fleet_autostart_undo ;;
  *) die "usage: swarmhud-fleet-s10.zsh fleet-install AlphaPro <payload> <s10-engine-bundle.sha256> | fleet-undo AlphaPro | fleet-update AlphaPro <payload> | fleet-undo-update AlphaPro | upgrade <Mac> <payload> | undo-s10 <Mac> | provision <Mac> | undo-provision <Mac> | install-engine <Mac> <s10-engine-bundle.sha256> | undo-engine <Mac> | enable <Mac> | undo <Mac> | status <Mac>" 2 ;;
esac
