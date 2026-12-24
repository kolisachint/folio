# Folio for the reMarkable 2

For the reMarkable 2 only. The scripts refuse any other tablet. Run them on a
Mac or Linux computer, in this folder, with the tablet on USB and awake.

## Once per computer: the ssh key

The scripts use the key `~/.ssh/remarkable`. If Folio's scripts worked on this
computer before, skip this part.

    ssh-keygen -t ed25519 -f ~/.ssh/remarkable -N ""
    cat ~/.ssh/remarkable.pub | ssh root@10.11.99.1 'mkdir -p ~/.ssh && cat >> ~/.ssh/authorized_keys'

The second command asks to accept the tablet, then for its password. The
password is on the tablet: Settings, Help, Copyrights and licences, at the end
(an update may move it).

## Install

    bash install.sh
    bash add-books.sh ~/Books/*.epub
    bash run.sh

`install.sh` copies Folio to `/home/root/folio` and starts nothing. It never
touches books, notes or reading places. Run it again to update: stop Folio
first. EPUB, PDF, Markdown and text files can be added.

`run.sh` starts Folio in place of the tablet's own screen, and waits until it
ends. The tablet's own screen then comes back.

## Start it without a computer

    bash enable.sh

It shows what it will do and asks first. From then on, five fingers held still
on the screen for 1.5 seconds start Folio. After an update of the tablet's
system, run it again.

## Go back to the tablet's own screen

Any one of these:

- hold five fingers on the screen for 2 seconds;
- `bash stop.sh` on the computer;
- wait: Folio ends after 30 minutes without a touch.

If the tablet's own screen is ever left down:

    ssh -i ~/.ssh/remarkable root@10.11.99.1 'systemctl reset-failed xochitl && systemctl start xochitl'

## Remove

    bash disable.sh

This removes the five-finger start. Folio, its books and its notes stay in
`/home/root/folio` until you delete that folder. Your highlights and notes made
in Folio are in there too.

## In this folder

`BUILD.txt` says which commit this is, with checksums. `licenses/` has the
licences. Every script has `--help`.
