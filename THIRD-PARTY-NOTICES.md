# Other people's work in bobamanager

bobamanager's own code is under the MIT license (see `LICENSE`). The exe also
carries the following, each under its own terms.

## Geist and Geist Mono fonts

Copyright (c) 2023 Vercel, in collaboration with basement.studio.
SIL Open Font License 1.1. The bundled files are cut down to the characters the
app draws. License text: `OFL.txt` (in `assets/fonts` in the source, in
`licenses` in the download). The icon's letters are drawn with Geist too.

## PawnIO AMDFamily17, AMDFamily10 and IntelMSR modules

From PawnIO.Modules by namazso, used unchanged to read the processor's
temperature.
GNU Lesser General Public License 2.1. License text: `COPYING` in
`assets/pawnio` in the source, `LGPL-2.1.txt` in `licenses` in the download.
Source code: https://github.com/namazso/PawnIO.Modules

To use a different build of a module, replace its
file in `assets/pawnio` and run `cargo build --release`.

The PawnIO driver itself is not included. You install it yourself from
https://pawnio.eu

## Rust libraries

- ttf-parser, Copyright (c) 2018 Yevhenii Reizner
- windows-sys and windows-link, Copyright (c) Microsoft Corporation
- the Rust standard library, Copyright (c) The Rust Project Contributors

Each is offered under MIT or Apache 2.0. They are used here under MIT:

> Permission is hereby granted, free of charge, to any person obtaining a copy
> of this software and associated documentation files (the "Software"), to deal
> in the Software without restriction, including without limitation the rights
> to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
> copies of the Software, and to permit persons to whom the Software is
> furnished to do so, subject to the following conditions:
>
> The above copyright notice and this permission notice shall be included in
> all copies or substantial portions of the Software.
>
> THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
> IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
> FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
> AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
> LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
> OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
> SOFTWARE.

## Toolchain

The downloadable exe is built with the GNU toolchain and links parts of the
MinGW-w64 runtime, which its authors release under permissive terms:
https://www.mingw-w64.org
