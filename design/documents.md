<!-- SPDX-License-Identifier: BUSL-1.1 -->
# The documents

What each document settles, so that each thing is said once. One that is not written yet lists what it has
to answer, and is written as its part is built.

## Written

| Document | What it settles |
| --- | --- |
| [Journeys](README.md) | what people do with Portal Remote, and how to tell that it worked |
| [Vocabulary](vocabulary.md) | the words the others use in a special sense |
| [Inside an application](inside-an-application.md) | what is the application's to do and what is Portal Remote's, and how the two are joined |
| [Session](session.md) | the rules each side keeps, over [`remote.contract`](../remote.contract): being let in, losing the connection, pictures, inputs, and ending |
| [Systems](systems.md) | what a computer has to do to be shown |

## To write

| Document | What it has to answer | Journeys that need it |
| --- | --- | --- |
| The page element | What it takes and gives, as messages an application can carry over any connection. How it tells that connection from a quiet one, and lets go of keys when it goes. Zoom, touch, and pointer. Which keys it sends as keys and which as text. How the keyboard goes back to the page. What a screen reader is told. | *Put it in my own application*, *Do one small thing from my phone* |
| Linux with no desktop | Which displays there are, and why one can't be shown. How a picture's layout is worked out, and the formats it can be corrected to. How keys and the pointer reach programs. | *Bring a computer back* |
| Windows desktop | Reading several displays. The sign-in, lock and permission screens. What it needs to run as, with no one there. | *Work on my own computer from somewhere else*, *Help someone with their computer* |
| Ubuntu desktop | The same, and how often the desktop asks someone to allow it. | the same |
| Measuring | How long typing and clicking take to show, how far behind a changing picture is, and how long a still one takes to be exact, measured alike in each release. | *Put it in my own application* |
| Guide: put it in an application | From an empty program to a display on a page, with the contract, both sides, and a test. | *Put it in my own application* |
| Guide: use it from a script | A picture, a click, some text, and what each failure means. | *Put it in my own application* |

## The order of the work

1. **The two sides, over a made-up computer.** Built: `remote.contract`, `shown`, `Viewer`, and their tests.
2. **Linux with no desktop.** Portal Rescue reads framebuffers now, so this is the shortest way to a real
   display, and shows whether `System` asks for the right things.
3. **The page element, and measuring.** Measuring comes with the first element, so that each change after it is
   compared.
4. **Portal Rescue uses it,** in place of its own `screen` and `framebuffers`.
5. **Windows, then Ubuntu.**
