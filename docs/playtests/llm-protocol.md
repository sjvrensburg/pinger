# LLM playtest protocol (P6-11)

An LLM plays whole dives through `pinger-mcp`, knowing what a human tester knows and no more. The aim is to find what
the cockpit does not tell a pilot, before human testers spend an evening on it. It does not measure fear or fun.

## The pilot

- `scripts/llm-dive.sh MODEL OUT_DIR [pinger-mcp options]` runs one dive: a fresh headless Claude Code whose only tools
  are `pinger-mcp`'s. It has no files, shell, settings or memory, so it cannot read this repository.
- It is told [`llm-pilot-prompt.md`](llm-pilot-prompt.md) and the player guide
  ([`../agent/llm-player-guide.md`](../agent/llm-player-guide.md)), word for word the same in every run. Do not explain
  the game in the prompt. If the pilot lacks something, that is a finding.
- To test whether a pilot can *use* something it knows about, `PINGER_LLM_TIP=FILE` adds a text to the prompt (round
  four told pilots what clefts are for). Such a round says nothing about what the game explains by itself.
- A pilot that has read the documentation, the sector's map or an earlier dive is a different test. Say so in the report.

## A round

1. Build: `cargo build --release -p pinger -p pinger_playtest`. Note the commit.
2. Fix the variants (seed, sector, `--set`), and pass `--pin-seed` with `--seed`: a pilot may ask `start_session` for
   a seed of its own (vs-02), and would then fly another cave. At least **three dives per variant**: one dive says
   little, because one strike decides it.
3. Run them. The provider's address and key come from the environment. Each dive is its own process, and nothing needs
   to watch it.
4. Check that every replay re-runs: `target/release/pinger --headless cpu --replay FILE --summary out.json`.
5. Read the notes (`recording.note_log` in the summary) and the closing report (`result.json`).

## What to write down

- Per dive: how it ended, recorders aboard, game time, hull, tool calls, and whether the contract was met.
- **Confusion points**: each with the note's words and tick, what the screen showed then, and one of these causes:
  - *harness*: a human would have seen or heard it, and the text did not carry it. Fix it before the next round,
    because every other finding of the round depends on it.
  - *game*: a human would not have known either.
  - *pilot*: it was on the screen and in the guide.
- Check a claim of the pilot's against the replay before filing it. Pilots misread screens with confidence.
- With three dives per variant, give counts, not percentages, and do not call a difference an improvement.

Reports go to `docs/playtests/`; dives and replays stay in `out/`.
