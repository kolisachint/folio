#!/bin/sh
# Gives Wi-Fi back as the owner had it. Folio turns it off while it runs and
# notes state/wifi-was-on; for an owner who had it off it notes
# state/wifi-was-off before it turns it on to send. This puts it back where
# Folio could not (a crash, an empty battery); a note from any boot counts.
# Run when a Folio unit ends and when the tablet starts (folio-launch), always
# under `timeout 5`. Runs ON the tablet, from /home/root/folio/.
DIR=${FOLIO_DIR:-$(dirname "$0")}
WAS_ON="$DIR/state/wifi-was-on"
WAS_OFF="$DIR/state/wifi-was-off"
if [ -f "$WAS_ON" ]; then
  want=on
elif [ -f "$WAS_OFF" ]; then
  want=off
else
  exit 0
fi

# A Folio that runs looks after it. The unit that is ending is "deactivating".
for unit in folio folio-app; do
  case "$(systemctl is-active "$unit" 2>/dev/null)" in
    active|activating|reloading) exit 0 ;;
  esac
done

# NetworkManager may not be up yet just after a start.
tries=1
until nmcli radio wifi "$want"; do
  [ "$tries" -lt 4 ] || exit 1
  tries=$((tries + 1))
  sleep 1
done
rm -f "$WAS_ON" "$WAS_OFF"
