# Asset licences

## Policy (decided 2026-12-12)

Allowed third-party asset licences:

| Licence | Allowed | Notes |
|---|---|---|
| CC0 / public domain | ✅ | Includes US federal works (e.g. NOAA), but verify each recording's page |
| CC-BY 3.0 / 4.0 | ✅ | Attribution must appear in the credits |
| SIL OFL 1.1 | ✅ | Fonts only |
| MIT / Apache-2.0 / BSD / Zlib | ✅ | For data shipped inside crates (e.g. HRIR sets) |
| CC-BY-SA, any NC variant, GPL/LGPL assets | ❌ | Share-alike or non-commercial terms are incompatible with a proprietary commercial release |
| "Free to use", no explicit licence, AI-generated with unclear terms | ❌ | Ask the project lead |

Every third-party file needs a row below, added in the same commit as the file.
Self-made assets get a row with Source = "original".

| Path | Source | Author | Licence | Modified? |
|---|---|---|---|---|
| `fonts/VT323-Regular.ttf` | [google/fonts `ofl/vt323`](https://github.com/google/fonts/tree/main/ofl/vt323) (upstream [phoikoi/VT323](https://github.com/phoikoi/VT323)) | Peter Hull, The VT323 Project Authors (2011) | SIL OFL 1.1 | No |
| `fonts/VT323-OFL.txt` | the font's licence text, from the same directory (`OFL.txt`) | The VT323 Project Authors | SIL OFL 1.1 | Renamed only |
