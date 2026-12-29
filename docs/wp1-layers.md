# The three layers of OpenForm on the watch

Set by the owner on 30 December 2026.

| Layer | What it is | State |
|---|---|---|
| 1. Open the watch | The doorway in the firmware (`wp1-stub`) and the core that starts our code | Done, on the real watch |
| 2. OpenForm is on the watch | A watch without an owner always offers itself with a code. OpenForm on the phone scans it once | The app and the scan exist. It still has to be started from a computer |
| 3. The watch belongs to the person | One of their devices in the account mesh. OpenForm owns everything on it | Not built. Needs the account mesh and OpenForm on the phone |

## Workarounds that end with layer 3

- The drawer and its separate apps. They become OpenForm modules or go.
- The Watch Bridge app on the phone. OpenForm on the phone takes over.
- `scripts/openform-pair.py` and the button on the review page.

They keep working until then. No new features go into them.

## Fixed rules

- The watch never holds an account key. Whoever has the watch in hand can read its memory, so another own device answers
  for it.
- The maker's system stays reachable.
- The code needs random numbers, which this watch collects from finger movement. See
  [openform-cards.md](openform-cards.md).
