# Next firmware flash of the Watch Pro 1

Changes to `wp1-stub` wait here until enough of them are worth one flash. Nothing on this list is urgent, and a flash
needs the owner's explicit approval. The watch runs `wp1-stub` v4 (tag `wp1-stub-v4`).

The code is on the branch `wp1-stub-next`.

| Change | Why | If it waits | State |
|---|---|---|---|
| `fs_sync` at `0x100A6229` instead of `0x100A622B` | The call skips its first instruction and follows a leftover register | The stub calls it when the watch starts and when a new drawer opens for the first time. A hang there is possible but has not been seen. The core, the drawer and the apps already use the right address | One byte differs from v4. The drawer, app, Bluetooth and crash guard tests pass in the emulator. Not flashed |

## Before flashing

1. Raise the stub version so the watch can tell which one it runs.
2. Run the emulator tests with the new stub, including the crash guard and the update path.
3. Check that the stock restore image is at hand. It has never been installed on a real watch.
4. Charge the watch and keep it next to the phone until the update is done.
