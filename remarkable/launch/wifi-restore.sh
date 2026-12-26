#!/bin/sh
# Gives Wi-Fi back as the owner had it. Folio turns it off while it runs and
# notes state/wifi-was-on; this turns it on again where Folio could not (a
# crash, an empty battery). Run when a Folio unit ends and when the tablet
# starts (folio-launch), always under `timeout 5`. Runs ON the tablet, from
# /home/root/folio/.
DIR=${FOLIO_DIR:-$(dirname "$0")}
MARKER="$DIR/state/wifi-was-on"
[ -f "$MARKER" ] || exit 0

# A Folio that runs looks after it. The unit that is ending is "deactivating".
for unit in folio folio-app; do
  case "$(systemctl is-active "$unit" 2>/dev/null)" in
    active|activating|reloading) exit 0 ;;
  esac
done

# NetworkManager may not be up yet just after a start.
tries=1
until nmcli radio wifi on; do
  [ "$tries" -lt 4 ] || exit 1
  tries=$((tries + 1))
  sleep 1
done
rm -f "$MARKER"
