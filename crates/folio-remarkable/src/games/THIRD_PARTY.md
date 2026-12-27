# Work of others in the games

Folio's games are its own code under Folio's MIT licence. Parts of them
follow or adapt the projects below. The files say at the top what they took.

| Project | Used for |
| --- | --- |
| [PaperGames](https://github.com/YourChaosChris/PaperGames), its last MIT version (v253, commit `ce68675`) | twenty of the small drawings in `pics.rs`; the rules and some of the tablet's play in tic tac toe, checkers, ludo, mancala, sea battle, snakes and ladders; the ideas of picture sudoku and odd one out |
| [OpenMove](https://github.com/InstantlyMoist/OpenMove) | how the tablet weighs a position in chess and big tic tac toe, the idea of race track, the rules of paper soccer, the search in word ladder, the look of the cars in traffic jam, some words in draw and guess |
| [Inkboard](https://github.com/bekharsky/inkboard) | the rules of chess (`chess/rules.rs`) and the outlines of the pieces (`chess/pieces.rs`) |
| [Classic Estate](https://github.com/5968qqq/classic-estate) | ideas for how the tablet weighs a shop in Rich market |
| [SCOWL / ESDB](https://github.com/en-wl/wordlist), with 12dicts and ENABLE (public domain) | the word lists in `words/`; rude and grim words were taken out |

The puzzles of traffic jam and star battle, the boards, the clues, the word
groups, the shops of Rich market, the dot pictures and the other drawings
were made for Folio.

## MIT License (PaperGames, OpenMove, Inkboard, Classic Estate)

Copyright (c) 2025 Christopher Müller (PaperGames)\
Copyright (c) 2026 the OpenMove contributors (OpenMove)\
Copyright (c) 2026 Justin Wash (Chesskom components, in Inkboard)\
Copyright (c) 2026 Inkboard contributors (Inkboard)\
Copyright (c) 2026 5968qqq (Classic Estate)

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

## SCOWL / ESDB (word lists)

Copyright 2000-2026 by Kevin Atkinson

Permission to use, copy, modify, distribute, and sell any part of the English
Speller Database (ESDB, previously known as SCOWLv2), or word lists
created from it, is hereby granted without fee, provided that the above
copyright notice appears in all copies and that both the above copyright
notice and this notice appear in supporting documentation.  Kevin Atkinson
makes no representations about the suitability of this database for any
purpose.  It is provided "as is" without express or implied warranty.

ESDB is derived from many sources, most of which are in the Public Domain.
Data from the Corpus of Contemporary American English (COCA) was also used.

All data from COCA comes from 3-gram data that is not freely available;
however, the usage is within the rights given by the NDA that was signed when
purchasing the data.  Data from COCA is also used in such a way that a
separate COCA license is not required as long as this notice is preserved.
More information on COCA is available at https://www.english-corpora.org/.

The primary source of words for ESDB comes from 12dicts and ENABLE2K.  Both
are in the Public Domain, but Alan Beale <biljir@pobox.com> deserves special
credit as he is the author of 12dicts and a major contributor to ENABLE2K.  In
addition, he gave me an incredible amount of feedback and created a number of
special lists in order to help improve the overall quality of ESDB.
