# CMF Watch Pro

OpenForm on the CMF Watch Pro as a `hosted` micro-surface client: an app on the watch draws what OpenForm sends, over
a sealed link. Model `D395`, firmware `11.0.0.57`, no other. An earlier demo showed cards on a real watch on
25 December 2026. This version has only run in a simulator.

## Access

| Part | Control | Proof | What it rests on |
|---|---|---|---|
| Screen, 410 x 502 | shared | measured | The earlier demo drew on the real watch |
| Touch | shared | simulated | Taps, drags and swipes against the app's code |
| Side button | shared | simulated | Short and double press. No hold code is documented |
| Vibration | shared | simulated | Haptic ops and wrong-code buzz |
| Battery level | shared | measured | Read from the real watch over Bluetooth; the app's own read is simulated |
| Motion | unavailable | | The app sends none |
| Heart rate | unavailable | | The app sends none |
| Storage | shared | simulated | One private file for the link keys. No storage for content |
| Clock | unavailable | | The app counts elapsed time for expiry; it reads no time of day |
| Microphone | unavailable | | Not exposed by the loader |
| Speaker | unavailable | | Not exposed by the loader |
| GPS | unavailable | | Not exposed by the loader |
| Watch face | unavailable | | Original firmware |
| Notifications | unavailable | | Original firmware |
| Wake-up | unavailable | | Original firmware |

`shared` means the original system can take it back at any time. The app runs only while it is on screen.

## Install

There is no public installer. Three separate steps; agreeing to one is not agreeing to the next. Check the watch's
firmware version first: nothing does it for you.

1. **Firmware (irreversible risk).** A small doorway is added to the original firmware. A failed or interrupted update
   can leave the sealed watch unusable. Never part of a one-tap install. Watches that already have it skip this.
2. **Loader.** Over Bluetooth. It starts apps and opens OpenForm by itself.
3. **App.** Over Bluetooth, into an app slot. Then pair: the computer shows a code, you type it on the watch.

## Use

Open the app area on the watch; OpenForm starts. Press the side button twice quickly to leave to the list of apps.
One press goes to OpenForm while a Bluetooth host is connected, and leaves when none is. After a crash or a failed
start the list of apps is shown instead.

## Remove

1. Unpair, which erases the keys. Without the computer: hold a still finger on the screen for five seconds while no
   card is shown.
2. Delete the app over Bluetooth.
3. To remove the loader, delete it over Bluetooth.
4. The doorway stays in the firmware. A restore image with the original firmware can be built; it was checked without
   a watch and has never been installed on one.

## Risks

- On `wp1-stub` v4 (`ABI 1.2`), `0x90A1..=0x90FF` require K1-AES authentication and `AT GETSECRET`/`SETSECRET` are disabled in flash; keep your K1 backup (`~/.config/openform/wp1-k1.json`, mode `0600`) private and never commit it.
- A wrong firmware write can end the watch (never needed again once v4 is installed).
- A firmware update from the maker is expected to remove the doorway, and the loader/core are built for `11.0.0.57` only.

## Known problems

- Not yet run on the real watch: starting by itself, pairing, the side button, expiry, the offline mark.
- It is not known whether the original firmware also reacts to a button press the app keeps.
- The corner radius of the screen is assumed.
- The test kit does not exist yet, so nothing here counts as tested.

## What only a firmware change could give

| Would be gained | From |
|---|---|
| Installing, deleting and opening need the person's permission, so a stranger cannot replace the app or read its keys | The commands live in the firmware doorway, which asks for no authentication |
| Watch face, waking up, notifications and the button outside the app | These stay with the original firmware; the doorway hooks only the app list, one app view and the custom Bluetooth commands |
| Level `native` | A firmware built from source. A blank image paints the screen in an emulator; it has no Bluetooth and no update support |

**How the maker's update path could recover the watch.** The original Bluetooth update screen is left untouched, so a
stock image with a higher version code can be offered to it (`wp2apps wp1 revert-image`). This works only while the
changed firmware still starts far enough to run Bluetooth and that screen. A second route through a serial loader needs
pads inside the sealed case.

**What could go wrong.** A bad or interrupted write leaves a watch that does not start, with no way back from outside.
A source-built firmware replaces early start-up and Bluetooth, so the update path itself may be gone; the porting notes
say never to put it on an only, sealed watch.

**Open questions.** Does a restore actually install on a real watch? Does the watch check the image checksum the way
the emulator does? What happens when the maker's app offers an update to a changed watch? Can the doorway reach the
watch face or wake-up at all on this firmware?
