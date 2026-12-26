# Folio for the reMarkable 2

For the reMarkable 2 only. The scripts refuse any other tablet. You need a Mac
(macOS 13 or newer) or a Linux computer, and the tablet on its USB cable, awake
and unlocked. Open Terminal in this folder (type `cd `, drag the folder onto the
window, press Return). All commands below run there.

## Once per computer: the ssh key

The scripts use the key `~/.ssh/remarkable`. If Folio's scripts worked on this
computer before, skip this part. (If `ssh-keygen` asks to overwrite a key,
answer `n`: you have it already. Go on with the second command.)

    ssh-keygen -t ed25519 -f ~/.ssh/remarkable -N ""
    cat ~/.ssh/remarkable.pub | ssh root@10.11.99.1 'mkdir -p ~/.ssh && cat >> ~/.ssh/authorized_keys'

The second command asks to accept the tablet (type `yes`), then for its
password. The password is on the tablet: Settings, Help, Copyrights and
licences, at the end (an update may move it).

## Install

    bash install.sh
    bash run.sh

`install.sh` copies Folio to `/home/root/folio` and starts nothing. `run.sh`
starts Folio in place of the tablet's own screen, and waits until it ends. The
tablet's own screen then comes back. Folio started this way ends by itself
after two hours; what you read and wrote is saved. The five-finger start below
has no such limit.

## Update

    bash stop.sh
    bash install.sh

It never touches books, notes or reading places. If you use the five-finger
start, `install.sh` ends with one more command to copy. If its last line says
`NOW RUN`, run the `enable.sh` command it names, too:

    bash enable.sh

## Books

On the tablet, open Add books in Folio and scan the code with a phone on the
same Wi-Fi. Or over the cable, with your own files (EPUB, PDF, Markdown, text):

    bash add-books.sh ~/Books/*.epub

To copy exported PDFs from the tablet into this folder:

    scp -O -i ~/.ssh/remarkable 'root@10.11.99.1:/home/root/folio/exported/*.pdf' .

## Start it without a computer

    bash enable.sh

It shows what it will do and asks first. From then on, five fingers held still
on the screen for 1.5 seconds start Folio. After an update of the tablet's
system, run it again.

## Go back to the tablet's own screen

Any one of these:

- tap Close Folio, on Folio's Home;
- hold five fingers on the screen for 2 seconds;
- `bash stop.sh` on the computer;
- wait: Folio ends after 10 minutes without a touch.

If the tablet's own screen is ever left down:

    ssh -i ~/.ssh/remarkable root@10.11.99.1 'systemctl reset-failed xochitl && systemctl start xochitl'

## When something is wrong

- "cannot reach root@10.11.99.1": the tablet is asleep, the cable carries no
  data, or the key is not on the tablet yet (first part above).
- "REMOTE HOST IDENTIFICATION HAS CHANGED", after an update of the tablet:
  `ssh-keygen -R 10.11.99.1`, then `ssh root@10.11.99.1 true` and type `yes`.
- Anything else: this writes Folio's log to `folio-log.txt`, to send along with
  `BUILD.txt`:

      ssh -i ~/.ssh/remarkable root@10.11.99.1 'cat /home/root/folio/state/folio.log' > folio-log.txt

Made for tablet software 3.29. If Folio does not start after a later update,
the tablet's own screen comes back by itself; look for a newer Folio.

## Remove

    bash disable.sh

This removes the five-finger start. Folio, its books and its notes stay in
`/home/root/folio` until you delete that folder. Your highlights and notes made
in Folio are in there too.

## In this folder

`BUILD.txt` says which commit this is, with checksums. `licenses/` has the
licences. Every script has `--help`.
