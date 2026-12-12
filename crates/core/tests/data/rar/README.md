# RAR 5 test archives

Sample archives from libarchive's test suite
(`libarchive/test/test_read_format_rar5_*.rar.uu`, decoded), used by the tests in
`crates/core/src/archive/rar.rs`. No RAR tool is needed to run the tests.

| File | Covers |
| --- | --- |
| `compressed.rar` | one compressed file |
| `solid.rar` | a solid archive: each file continues the previous one's window |
| `arm.rar` | the ARM filter |
| `win32.rar` | archive made on Windows, x86 (E8) filter, a directory entry |
| `blake2.rar` | a file with a BLAKE2sp hash instead of a CRC32 |
| `encrypted.rar` | stored and compressed files, some encrypted |
| `hardlink.rar` | a hard link entry |

Copyright (c) 2018 Grzegorz Antoniak. All rights reserved.

Redistribution and use in source and binary forms, with or without modification, are
permitted provided that the following conditions are met:

1. Redistributions of source code must retain the above copyright notice, this list of
   conditions and the following disclaimer.
2. Redistributions in binary form must reproduce the above copyright notice, this list
   of conditions and the following disclaimer in the documentation and/or other
   materials provided with the distribution.

THIS SOFTWARE IS PROVIDED BY THE AUTHOR(S) ``AS IS'' AND ANY EXPRESS OR IMPLIED
WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY
AND FITNESS FOR A PARTICULAR PURPOSE ARE DISCLAIMED. IN NO EVENT SHALL THE AUTHOR(S) BE
LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY
THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING
NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF
ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
