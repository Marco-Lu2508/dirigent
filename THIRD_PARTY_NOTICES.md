# Third-party notices

Dirigent is licensed under Apache-2.0 ([LICENSE](LICENSE)). Some parts are derived from, or link against, the
open-source projects below. Source files derived from one of them start with a header that names the project and
states that the file was modified (Apache-2.0 section 4(b)); copyright notices from the original files are kept.

Licences of all compiled dependencies are collected in CI with `cargo-about` and shipped as
`THIRD_PARTY_LICENSES.html` with every release.

## Codeg (Apache-2.0)

- Source: <https://github.com/spacering-net/codeg>
- Copyright: the Codeg contributors.
- Use in Dirigent: reference for the feature set ([docs/parity/codeg-commands.md](docs/parity/codeg-commands.md));
  session-store parsers and protocol handling may be derived (translated and modified) from Codeg's Rust backend.
- Codeg ships no NOTICE file. Its licence text is identical to Dirigent's [LICENSE](LICENSE).
- Dirigent does not use the Codeg name or logos (Apache-2.0 section 6).

## GooeyPi (MIT)

- Source: <https://github.com/am-will/gooey-pi>
- Use in Dirigent: reference for the Pi-family integration, agent-controlled browser and voice features
  ([docs/parity/gooeypi-features.md](docs/parity/gooeypi-features.md)); code may be derived from it.

```text
MIT License

Copyright (c) 2026 GooeyPi contributors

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
```

## Prime Agent (MIT)

- Source: <https://github.com/PrimeIntellect-ai/prime-agent>
- Use in Dirigent: the native Prime Agent driver (AGT-04) mirrors Prime's daemon wire types in `dirigent-prime`
  and reads recorded frames from prime-agent 0.10.5 as fixtures. Prime's `pa-types` is a pinned git dev-dependency
  used only by conformance tests (added in P1-T2). `pa-daemon` is not used.

```text
The MIT License (MIT)

Copyright (c) 2025-2026 Prime Intellect Ltd.

Permission is hereby granted, free of charge, to any person obtaining a copy of
this software and associated documentation files (the "Software"), to deal in
the Software without restriction, including without limitation the rights to
use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of
the Software, and to permit persons to whom the Software is furnished to do so,
subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS
FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR
COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER
IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN
CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

---

This software is a port of the Prime Agent TypeScript product, originally
Copyright (c) 2025 Mario Zechner, used under the MIT License.
```

## Hermes Agent (MIT, interoperability only)

- Source: <https://github.com/NousResearch/hermes-agent> (MIT License, Copyright (c) 2025 Nous Research)
- Use in Dirigent: Dirigent talks to Hermes through its public interfaces (ACP adapter, gateway APIs). No Hermes code
  is included; listed for completeness.
