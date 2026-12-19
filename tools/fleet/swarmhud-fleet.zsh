#!/bin/zsh -f
# SwarmHUD S8 fleet installer / undo (DRAFT, not yet run on any real Mac).
#
#   /bin/zsh -f swarmhud-fleet.zsh install <Mac> <payload.tgz>
#   /bin/zsh -f swarmhud-fleet.zsh undo <Mac>
#
# S9 (any number of Macs, user-chosen roles; AlphaPro, AirHub and AirClient only, never BotMachine):
#   /bin/zsh -f swarmhud-fleet.zsh install9 <Mac> <payload.tgz>   first run: role chooser + install;
#                                                                 re-run on an S9 install: role change only
#   /bin/zsh -f swarmhud-fleet.zsh undo9 <Mac>                    undoes the latest role change byte-exact if there
#                                                                 is one, otherwise removes the S9 install
# The role chooser reads one line (any non-empty subset of Owner,Doctor,Witness; Enter keeps the default or the current
# roles) and every step asks for its own typed phrase. The node id is derived from the host name (first 8 hex digits of
# SHA-256 of "swarmhud-s9-node", a NUL byte and the lowercase host), matching swarmhud_heal::cluster::node_id_for_host.
# A role change keeps a byte-exact copy of the prior config and install manifest under $BASE/.roles-undo/<n>/; undo9
# moves both back. The firewall rule is not touched by a role change (same binary).
#
# <Mac> is AlphaPro (node 1 Doctor), AirHub (node 2 Witness), AirClient (node 3 Owner) or BotMachine (sim host).
# Both modes check the Mac, print the plan, then read a typed approval phrase on stdin and change nothing unless it
# matches exactly.
#
# What install touches (only these, all under the current user's home):
#   ~/.local/share/swarmhud-s8/          binaries from the payload + install manifest
#   ~/.config/swarmhud/node-s8.conf      Mac, node id, role, HUD F2/F3 OFF, keys pending
#   ~/.local/bin/swarmhud                symlink to the installed TUI
# A file already at the conf or symlink path is moved to ~/.local/share/swarmhud-s8-backup/ and put back by undo.
#
# Firewall step (AlphaPro, AirHub, AirClient only; never on BotMachine): install reads and prints the macOS
# Application Firewall state and stealth mode. Firewall off: the step is skipped and says so. Firewall on: the prior
# rule for the node binary only ($BASE/bin/swarmhud-s8-net: none, allowed or blocked) is recorded in the install
# manifest, then, behind its own typed phrase, sudo socketfilterfw --add (only if there was no rule) and --unblockapp
# allow incoming connections for that one binary. Undo restores the recorded prior rule (--remove, --blockapp or
# --unblockapp) behind its own typed phrase. The global state, stealth mode, block-all and signed-app settings are
# never changed (no --set* option is ever used). The rule is tied to the binary (path + code signature, identifier
# com.davidrush.swarmhud.node): every update of the binary re-runs the firewall step.
# Never touched: ~/.zshrc and other shell files, ~/.ssh, any keychain, network settings, launchd, Homebrew; sudo is
# used only for the two socketfilterfw rule commands above.
emulate -L zsh
set -e -u -o pipefail
umask 022

MODE=${1:-}
MAC=${2:-}
PAYLOAD=${3:-}
case $MAC in
  AlphaPro)   NODE=1; ROLE=doctor ;;
  AirHub)     NODE=2; ROLE=witness ;;
  AirClient)  NODE=3; ROLE=owner ;;
  BotMachine) NODE=0; ROLE=sim-host ;;
  *) print -u2 "swarmhud-fleet: unknown Mac '$MAC' (AlphaPro, AirHub, AirClient, BotMachine)"; exit 2 ;;
esac
UPPER=${(U)MAC}
BASE=$HOME/.local/share/swarmhud-s8
BACKUP=$HOME/.local/share/swarmhud-s8-backup
CONF_DIR=$HOME/.config/swarmhud
CONF=$CONF_DIR/node-s8.conf
BIN_DIR=$HOME/.local/bin
LINK=$BIN_DIR/swarmhud
MANIFEST=$BASE/.install-manifest
NODE_BIN=$BASE/bin/swarmhud-s8-net
SFW=/usr/libexec/ApplicationFirewall/socketfilterfw
# Fixture hook for tools/s8_fleet_fixture_test.sh: honoured only inside its fixture homes on BotMachine, never on a real Mac.
if [[ -n ${SWARMHUD_FLEET_FIXTURE_FW:-} && $HOME == */tmp/s8fleet_fx/home-* ]]; then SFW=$SWARMHUD_FLEET_FIXTURE_FW; fi
FW_MAC=yes
if [[ $MAC == BotMachine ]]; then FW_MAC=no; fi
FW=untouched
RULE=none
S9=0
case $MAC in
  AlphaPro)   ROLES_DEFAULT=Doctor ;;
  AirHub)     ROLES_DEFAULT=Witness ;;
  AirClient)  ROLES_DEFAULT=Owner ;;
  *)          ROLES_DEFAULT="" ;;
esac
ROLES=$ROLES_DEFAULT
HOST9=${(L)MAC}
PEERS9=""
for p9 in AlphaPro AirHub AirClient; do [[ $p9 == $MAC ]] || PEERS9=${PEERS9:+$PEERS9,}${(L)p9}; done
ROLES_UNDO=$BASE/.roles-undo

# Canonical roles (Owner,Doctor,Witness order) from a comma list; empty, unknown or repeated names fail.
canon_roles() {
  local -a parts out
  local p o=0 d=0 w=0
  parts=("${(@s:,:)1}")
  (( $#parts )) || return 1
  for p in "${parts[@]}"; do
    p=${(L)${p//[[:space:]]/}}
    case $p in
      owner) (( o )) && return 1; o=1 ;;
      doctor) (( d )) && return 1; d=1 ;;
      witness) (( w )) && return 1; w=1 ;;
      *) return 1 ;;
    esac
  done
  out=()
  (( o )) && out+=(Owner)
  (( d )) && out+=(Doctor)
  (( w )) && out+=(Witness)
  print -r -- ${(j:,:)out}
}

node_id9() { print -n -- "swarmhud-s9-node\0$1" | shasum -a 256 | cut -c1-8; }

choose_roles() {
  local def=$1 reply="" c
  print "Roles for $MAC: one or more of Owner, Doctor, Witness, comma-separated (one Mac may hold several)."
  print "  Self-heal for an Owner needs a Doctor and a Witness on Macs other than that Owner;"
  print "  a single Mac runs Local (HUD works, self-heal unavailable)."
  print -n "Roles [Enter = $def] > "
  IFS= read -r reply || reply=""
  [[ -z ${reply//[[:space:]]/} ]] && reply=$def
  c=$(canon_roles "$reply") || die "roles '$reply' not understood (use Owner, Doctor, Witness): nothing changed" 8
  ROLES=$c
  print "roles: $ROLES"
}

write_conf9() {
  {
    print "# SwarmHUD S9 node config (written by swarmhud-fleet.zsh; removed by undo9)"
    print "mac=$MAC"
    print "host=$HOST9"
    print "node_id=$(node_id9 $HOST9)"
    print "roles=$ROLES"
    print "peers=$PEERS9"
    print "hud_f2=live-slot"
    print "hud_f3=live-slot"
    print "keys=pending (provisioned in a later stage; nothing is written to any keychain)"
    print "links=auto (Thunderbolt Bridge, Ethernet, Wi-Fi)"
  } > $CONF
}

die() { print -u2 "swarmhud-fleet: $1"; exit ${2:-1}; }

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
  local phrase=$1 what=${2:-approval} reply=""
  print "Type exactly:  $phrase"
  print -n "> "
  IFS= read -r reply || reply=""
  [[ $reply == "$phrase" ]] || die "$what phrase did not match: nothing changed" 4
  print "approved"
}

# Application Firewall (read-only): FW=on|off, plus the exact state and stealth lines.
fw_read() {
  FW_STATE_TEXT=$($SFW --getglobalstate 2>&1) || die "could not read the Application Firewall state ($SFW): nothing changed" 6
  FW_STEALTH_TEXT=$($SFW --getstealthmode 2>&1) || die "could not read the firewall stealth mode ($SFW): nothing changed" 6
  case $FW_STATE_TEXT in
    *"(State = 0)"*) FW=off ;;
    *"(State = 1)"*|*"(State = 2)"*) FW=on ;;
    *) die "unrecognised firewall state '$FW_STATE_TEXT': nothing changed" 6 ;;
  esac
}

# Rule for the node binary only (read-only, from --listapps): RULE=none|allowed|blocked.
fw_rule() {
  local -a L
  local i
  L=("${(@f)$($SFW --listapps 2>&1)}") || die "could not list the firewall rules ($SFW): nothing changed" 6
  RULE=none
  for (( i = 1; i <= $#L; i++ )); do
    if [[ ${L[i]% } == *" : $NODE_BIN" ]]; then
      case ${L[i+1]:-} in
        *"Block incoming"*) RULE=blocked ;;
        *"Allow incoming"*) RULE=allowed ;;
        *) die "unrecognised firewall rule line for $NODE_BIN: '${L[i+1]:-}'" 6 ;;
      esac
    fi
  done
}

# The firewall's global state and stealth mode must be exactly what they were (this script never changes them).
fw_same() {
  local s0=$FW_STATE_TEXT t0=$FW_STEALTH_TEXT
  fw_read
  [[ $FW_STATE_TEXT == "$s0" && $FW_STEALTH_TEXT == "$t0" ]] || die "firewall state or stealth mode changed unexpectedly (now '$FW_STATE_TEXT' / '$FW_STEALTH_TEXT')" 7
}

# Directories are recorded only when this install created them, so undo removes exactly those.
mkdir_rec() {
  local d=$1 p
  [[ -d $d ]] && return 0
  local -a missing
  missing=()
  p=$d
  while [[ ! -d $p ]]; do missing=($p $missing); p=${p:h}; done
  mkdir -p $d
  for p in $missing; do print -r -- "dir $p" >> $PENDING; done
}

do_install() {
  [[ -n $PAYLOAD && -f $PAYLOAD ]] || die "payload missing: nothing changed" 2
  [[ -e $MANIFEST ]] && die "SwarmHUD S8 is already installed for $MAC (run the undo block first): nothing changed" 3
  preflight
  if (( S9 )); then
    choose_roles $ROLES_DEFAULT
    print "SwarmHUD S9 install on $MAC: host $HOST9, node id $(node_id9 $HOST9), roles $ROLES, peers $PEERS9 (+ discovery)"
  else
  print "SwarmHUD S8 install on $MAC: node $NODE ($ROLE)"
  fi
  print "  will create  $BASE  (binaries + manifest)"
  print "  will write   $CONF"
  print "  will link    $LINK -> $BASE/bin/swarmhud"
  if [[ -e $CONF || -L $CONF ]]; then print "  existing $CONF will be moved to $BACKUP"; fi
  if [[ -e $LINK || -L $LINK ]]; then print "  existing $LINK will be moved to $BACKUP"; fi
  if [[ $FW_MAC == yes ]]; then
    fw_read
    print "  firewall     $FW_STATE_TEXT / $FW_STEALTH_TEXT"
    if [[ $FW == off ]]; then
      print "  firewall     the macOS Application Firewall is off: the firewall step is skipped (nothing to allow)"
    else
      fw_rule
      print "  firewall     rule for $NODE_BIN now: $RULE (recorded in the manifest before any change)"
      if [[ $RULE == allowed ]]; then
        print "  firewall     already allowed: no firewall change needed"
      else
        print "  firewall     will allow incoming connections for that binary only:"
        if [[ $RULE == none ]]; then print "                 sudo $SFW --add $NODE_BIN"; fi
        print "                 sudo $SFW --unblockapp $NODE_BIN"
        print "               (asks for its own phrase, then your password; the firewall and stealth mode stay on)"
      fi
    fi
  else
    print "  firewall     not touched on BotMachine (sim host)"
  fi
  print "  untouched    ~/.zshrc, ~/.ssh, keychains, network, launchd, Homebrew"
  if (( S9 )); then approve "INSTALL SWARMHUD S9 ON $UPPER AS ${(U)ROLES}"; else
  approve "INSTALL SWARMHUD S8 ON $UPPER"
  fi
  if [[ $FW == on && $RULE != allowed ]]; then approve "ALLOW SWARMHUD S8 NODE THROUGH FIREWALL ON $UPPER" "firewall approval"; fi
  local stage
  stage=$(mktemp -d "${TMPDIR:-/tmp}/swarmhud-s8-stage.XXXXXX")
  tar -xzf $PAYLOAD -C $stage
  if ( cd $stage/swarmhud-s8 && shasum -a 256 -c SHA256SUMS > /dev/null ); then :; else rm -rf $stage; die "payload contents failed SHA256SUMS: nothing changed" 5; fi
  PENDING=$stage.manifest
  : > $PENDING
  mkdir_rec $BASE
  mkdir_rec $CONF_DIR
  mkdir_rec $BIN_DIR
  if [[ -e $CONF || -L $CONF ]]; then mkdir_rec $BACKUP; mv $CONF $BACKUP/node-s8.conf; print -r -- "backup $CONF $BACKUP/node-s8.conf" >> $PENDING; fi
  if [[ -e $LINK || -L $LINK ]]; then mkdir_rec $BACKUP; mv $LINK $BACKUP/swarmhud; print -r -- "backup $LINK $BACKUP/swarmhud" >> $PENDING; fi
  cp -R $stage/swarmhud-s8/. $BASE/
  rm -rf $stage
  if (( S9 )); then write_conf9; print -r -- "stage s9" >> $PENDING; else
  {
    print "# SwarmHUD S8 node config (written by swarmhud-fleet.zsh; removed by undo)"
    print "mac=$MAC"
    print "node=$NODE"
    print "role=$ROLE"
    print "hud_f2=OFF"
    print "hud_f3=OFF"
    print "keys=pending (provisioned in a later stage; nothing is written to any keychain)"
    print "links=auto (Thunderbolt Bridge, Ethernet, Wi-Fi)"
  } > $CONF
  fi
  ln -s $BASE/bin/swarmhud $LINK
  print -r -- "file $CONF $(shasum -a 256 $CONF | cut -d' ' -f1)" >> $PENDING
  print -r -- "link $LINK $BASE/bin/swarmhud" >> $PENDING
  if [[ $FW == off ]]; then print -r -- "fwskip off off" >> $PENDING; fi
  if [[ $FW == on ]]; then print -r -- "fw $NODE_BIN $RULE" >> $PENDING; fi
  mv $PENDING $MANIFEST
  print "installed on $MAC: $(ls $BASE/bin | tr '\n' ' ')"
  if [[ $FW == off ]]; then
    print "firewall: the macOS Application Firewall is off, so the firewall step was skipped"
  elif [[ $FW == on && $RULE == allowed ]]; then
    print "firewall: $NODE_BIN was already allowed; nothing changed"
  elif [[ $FW == on ]]; then
    local prior=$RULE
    if [[ $prior == none ]]; then sudo $SFW --add $NODE_BIN; fi
    sudo $SFW --unblockapp $NODE_BIN
    fw_same
    fw_rule
    [[ $RULE == allowed ]] || die "firewall rule for $NODE_BIN is '$RULE' after --unblockapp (expected allowed); undo restores '$prior'" 7
    print "firewall: $NODE_BIN may accept incoming connections (prior rule: $prior); firewall and stealth mode unchanged"
    print "firewall: the rule is tied to this binary, so every SwarmHUD update re-runs this step"
  fi
  print "undo: paste the Undo on $MAC block"
}

do_undo() {
  if [[ ! -e $MANIFEST ]]; then print "SwarmHUD S8 is not installed for $MAC: nothing to undo"; return 0; fi
  preflight
  local kind a b l prior="" fwskip=no restore=no
  local -a lines
  lines=("${(@f)$(cat $MANIFEST)}")
  for l in $lines; do
    kind=${l%% *}; b=${l##* }
    if [[ $kind == fw ]]; then prior=$b; fi
    if [[ $kind == fwskip ]]; then fwskip=yes; fi
  done
  print "SwarmHUD S8 undo on $MAC: removes what the install recorded in $MANIFEST and restores backups"
  if [[ $FW_MAC == no ]]; then
    print "  firewall     not touched on BotMachine (sim host)"
  elif [[ -n $prior ]]; then
    fw_read
    fw_rule
    print "  firewall     $FW_STATE_TEXT / $FW_STEALTH_TEXT"
    if [[ $RULE == "$prior" ]]; then
      print "  firewall     rule for $NODE_BIN is already its prior state ($prior): firewall step skipped"
    else
      restore=yes
      print "  firewall     will restore the rule for $NODE_BIN from $RULE to its prior state: $prior"
      case $prior in
        none) print "                 sudo $SFW --remove $NODE_BIN" ;;
        blocked) if [[ $RULE == none ]]; then print "                 sudo $SFW --add $NODE_BIN"; fi; print "                 sudo $SFW --blockapp $NODE_BIN" ;;
        allowed) if [[ $RULE == none ]]; then print "                 sudo $SFW --add $NODE_BIN"; fi; print "                 sudo $SFW --unblockapp $NODE_BIN" ;;
      esac
      print "               (asks for its own phrase, then your password; the firewall and stealth mode stay on)"
    fi
  elif [[ $fwskip == yes ]]; then
    print "  firewall     was off at install, so the install skipped it: nothing to undo"
  else
    print "  firewall     untouched by the install: nothing to undo"
  fi
  if grep -qx "stage s9" $MANIFEST; then approve "UNDO SWARMHUD S9 ON $UPPER"; else
  approve "UNDO SWARMHUD S8 ON $UPPER"
  fi
  if [[ $restore == yes ]]; then
    approve "REMOVE SWARMHUD S8 NODE FROM FIREWALL ON $UPPER" "firewall undo"
    case $prior in
      none) sudo $SFW --remove $NODE_BIN ;;
      blocked) if [[ $RULE == none ]]; then sudo $SFW --add $NODE_BIN; fi; sudo $SFW --blockapp $NODE_BIN ;;
      allowed) if [[ $RULE == none ]]; then sudo $SFW --add $NODE_BIN; fi; sudo $SFW --unblockapp $NODE_BIN ;;
    esac
    fw_same
    fw_rule
    [[ $RULE == "$prior" ]] || die "firewall rule for $NODE_BIN is '$RULE', not its prior '$prior': SwarmHUD files left in place, run the undo block again" 7
    print "firewall: rule for $NODE_BIN restored to its prior state ($prior); firewall and stealth mode unchanged"
  fi
  for l in $lines; do
    kind=${l%% *}; a=${${l#* }%% *}; b=${l##* }
    case $kind in
      link) if [[ -L $a && $(readlink $a) == $b ]]; then rm -f $a; fi ;;
      file) if [[ -f $a && $(shasum -a 256 $a | cut -d' ' -f1) == $b ]]; then rm -f $a; else print "kept modified $a"; fi ;;
    esac
  done
  for l in $lines; do
    kind=${l%% *}; a=${${l#* }%% *}; b=${l##* }
    if [[ $kind == backup && ( -e $b || -L $b ) ]]; then mv $b $a; fi
  done
  rm -rf $BASE
  for l in ${(Oa)lines}; do
    kind=${l%% *}; a=${l#* }
    if [[ $kind == dir && -d $a ]]; then rmdir $a 2>/dev/null || true; fi
  done
  print "undone: SwarmHUD S8 removed from $MAC"
}

# S9 role change on an existing S9 install (re-run of the install block).
do_roles() {
  preflight
  local cur n newsha tmpm
  cur=$(sed -n 's/^roles=//p' $CONF 2>/dev/null | head -1)
  [[ -n $cur ]] || die "$CONF has no roles= line: nothing changed" 8
  choose_roles $cur
  if [[ $ROLES == "$cur" ]]; then print "roles on $MAC are already $ROLES: nothing changed"; return 0; fi
  print "SwarmHUD S9 role change on $MAC: $cur -> $ROLES"
  print "  will rewrite $CONF (a byte-exact copy of it and of the install manifest is kept for the undo block)"
  print "  firewall     not touched (same binary; roles are config only)"
  print "  untouched    binaries, ~/.zshrc, ~/.ssh, keychains, network, launchd, Homebrew"
  approve "CHANGE SWARMHUD ROLES ON $UPPER TO ${(U)ROLES}" "role change"
  n=1
  while [[ -e $ROLES_UNDO/$n ]]; do n=$((n+1)); done
  mkdir -p $ROLES_UNDO/$n
  cp -p $CONF $ROLES_UNDO/$n/conf
  cp -p $MANIFEST $ROLES_UNDO/$n/manifest
  write_conf9
  newsha=$(shasum -a 256 $CONF | cut -d' ' -f1)
  tmpm=$MANIFEST.new
  awk -v c="$CONF" -v s="$newsha" '{ if (index($0, "file " c " ") == 1) print "file " c " " s; else print }' $MANIFEST > $tmpm
  mv $tmpm $MANIFEST
  print "roles on $MAC: $ROLES (was $cur); undo: paste the S9 Undo on $MAC block"
}

do_undo_roles() {
  local n=0 i prev cur
  for i in $ROLES_UNDO/*(N/); do (( ${i:t} > n )) && n=${i:t}; done
  preflight
  cur=$(sed -n 's/^roles=//p' $CONF 2>/dev/null | head -1)
  prev=$(sed -n 's/^roles=//p' $ROLES_UNDO/$n/conf | head -1)
  print "SwarmHUD S9 role-change undo on $MAC: roles $cur -> $prev (config and manifest restored byte-exact)"
  print "  firewall     not touched"
  approve "UNDO SWARMHUD ROLE CHANGE ON $UPPER" "role-change undo"
  mv -f $ROLES_UNDO/$n/conf $CONF
  mv -f $ROLES_UNDO/$n/manifest $MANIFEST
  rmdir $ROLES_UNDO/$n
  rmdir $ROLES_UNDO 2>/dev/null || true
  print "roles on $MAC restored to $prev; paste the S9 Undo block again to remove SwarmHUD"
}

s9_only() { [[ $MAC != BotMachine ]] || die "S9 blocks are for AlphaPro, AirHub and AirClient only; BotMachine is the build, test and sim host: nothing changed" 2; }

PENDING=/dev/null
case $MODE in
  install) do_install ;;
  undo) do_undo ;;
  install9)
    s9_only; S9=1
    if [[ -e $MANIFEST ]]; then
      grep -qx "stage s9" $MANIFEST || die "SwarmHUD S8 is installed for $MAC: paste the S8 Undo on $MAC block first, then this block: nothing changed" 3
      do_roles
    else
      do_install
    fi ;;
  undo9)
    s9_only
    if [[ -n $(print -l $ROLES_UNDO/*(N/)) ]]; then do_undo_roles
    elif [[ -e $MANIFEST ]] && ! grep -qx "stage s9" $MANIFEST; then die "the install for $MAC is S8, not S9: use the S8 Undo on $MAC block: nothing changed" 3
    else do_undo; fi ;;
  *) die "usage: swarmhud-fleet.zsh install <Mac> <payload.tgz> | undo <Mac> | install9 <Mac> <payload.tgz> | undo9 <Mac>" 2 ;;
esac
