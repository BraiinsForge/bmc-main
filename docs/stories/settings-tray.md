# Settings Tray

A persistent overlay, reachable from any scene, that gives quick access to core system settings — brightness, sound
volume, night mode, device restart, and Wi-Fi reconfiguration — without leaving the current scene or opening the web UI.
On the Deck it also opens Settings, where the alarms are managed.

## User stories

### Reveal and dismiss the tray from anywhere

> As a user, I want to swipe down from the top edge to reveal a settings tray from any scene so that core controls are
> always one gesture away.

- Swiping down from the top edge reveals the tray on top of whatever scene is showing.
- A predominantly vertical upward swipe dismisses it; a horizontal drag across the controls does not. On the Deck only
  the main page takes the swipe, so a swipe in Settings never closes it by accident.
- The tray dismisses itself after 15 seconds without interaction, and after 10 minutes in the Deck's Settings, where
  setting an alarm takes longer.
- The tray retracts on its own if a full-screen screen takes over while it is open — for example when an alarm starts
  ringing — so it never sits on top of that screen.
- While the tray is sliding in or out it does not react to touch, so a late tap cannot trigger a control mid-animation.

### Adjust brightness and volume

> As a user, I want to adjust screen brightness and sound volume from the tray so that changes take effect immediately
> where I am.

- Brightness and volume each step up or down through a pair of buttons on the round display; the Deck takes both from
  sliders, and the BMM101 its brightness. The value applies immediately and persists after the tray is dismissed.
- The values reflect the current system state when the tray opens, including changes made elsewhere (for example from
  the web UI) while the tray is open.
- While the user is stepping a value, delayed feedback of earlier values never bounces it back.

### Toggle night mode

> As a user, I want to see and toggle night mode from the tray so that I can override the schedule on the spot.

- The tray shows whether night mode is currently on or off, and — when a schedule is configured and the display has room
  to label its buttons — the time until the current state lasts.
- Tapping the toggle switches night mode immediately.

### Restart the device deliberately

> As a user, I want to restart the device from the tray, with a confirmation step, so that a stray tap can never reboot
> it.

- On the Deck, Restart lives in Settings › System. A tap asks first: "Restart the Deck?", with Cancel and Restart. The
  question stays while the Deck goes down, its button reading "Restarting…", and if the Deck does not restart it says
  why in the question until it is closed, with Restart there to try again.
- Elsewhere Restart requires press-and-hold; a filled circle fades in behind the button and shrinks into it while
  holding, and releasing early cancels. Completing the hold restarts the device.
- From the moment a hold (restart or Wi-Fi) starts until its outcome has been shown, a notice above the buttons reports
  it: what the hold will do and how to cancel it, then that it is underway, then why it failed if it did. Everything but
  the held button dims and ignores touches meanwhile, except the close button, so the tray can always be left.
- While a firmware upgrade is being applied the device declines the restart and says why, so an upgrade can never be
  corrupted by a manual reboot.

### See the device's address

> As a user, I want the tray to show the device's IP address so that I can reach its web UI from my phone without
> hunting for it.

- The tray shows the device's current IP address on every device.
- When no address is available, the tray shows a placeholder rather than a stale or invented one.
- Where the display has the room, the tray also shows the hostname and a QR code that opens the web UI when scanned.

### Reconfigure Wi-Fi from the device

> As a user, I want to restart Wi-Fi setup from the tray so that I can re-home the device onto a new network without the
> web UI.

- On the BMM101 and the round BFM100, a hold-to-confirm "Reconfigure Wi-Fi" button starts the Wi-Fi setup access point;
  the tray then shows the setup network to join from a phone.
- On the Deck, Reconfigure Wi-Fi lives in Settings › Network, beside the network's details. A tap asks first, saying
  that setup will open on the screen; once setup starts the tray closes onto the setup screen, which offers to set up on
  the Deck or in a web browser. A setup that does not start says so in the question.
- The tray shows the connection status: the connected network and signal strength, or that the Ethernet cable carries
  the connection.

### Manage alarms from the Deck

> As a user, I want to see, switch, add, change and delete my alarms on the Deck itself so that I do not need the web UI
> or my phone to set tomorrow's alarm.

- The tray's main page shows when the next alarm rings; its Alarms tile and the Settings button open the alarm list.
- The list shows every alarm with its time in the user's 12- or 24-hour format, its days from the user's first day of
  the week, when it rings next, and a switch; four alarms show at a time, with arrows for more.
- A switch turns an alarm on or off at once; if the device refuses, the switch flips back and the row says why, such as
  "Couldn't set it to ring" or "Took too long".
- A snoozed alarm says so: "Snoozed · in 4m".
- "Add alarm" and a tap on an alarm open the editor: the hour and the minute on two wheels, each with arrows, and the
  days as chips. Beside the editor's title, a line says how long until the alarm rings, right across a clock change too.
- Saving an alarm that was off turns it on, as a time set for an alarm is one it is meant to ring at. A new alarm takes
  the web UI's default sound and snooze; a changed one keeps its name, sound and snooze.
- Closing the editor once anything was touched asks before dropping the changes, even if they were changed back;
  deleting an alarm asks first. The tray timing out, or closing for a ringing alarm, drops the changes and leaves the
  alarm as it was stored.
- A save or a delete the device refuses keeps the editor and its changes, and says why: the change was not stored, the
  alarm could not be set to ring, or the device took too long to answer.
- A new alarm the Deck said took too long to add never rings: if the device adds it late after all, the Deck deletes it,
  and saving again leaves one alarm.
- Changes made in the web UI while the tray is open show at once in the list. An open editor keeps what is on its
  wheels, so nothing moves under the finger; saving over a change to its time or days made in the web UI meanwhile asks
  first: "Save anyway?"

### Manage scenes from the Deck

> As a user, I want to switch, reorder, lay out and delete my scenes on the Deck itself so that I do not need the web UI
> to change what the screen shows.

- Settings › Scenes lists every scene in its cycling order, five at a time with arrows for more, each with its widgets
  and a switch; the page opens on the scene on screen.
- A switch turns a scene on or off at once, the last one on included, which leaves the screen showing the logo alone. If
  the device refuses, the switch flips back and the row says why: the Deck is busy, it runs as many widgets as it can,
  or the switch did not turn.
- Reorder lets the owner pick a scene and move it up, down, to the top or to the bottom.
- "New scene" and a tap on a scene open the editor: the Deck's screen drawn large with its slot grid, a + on each free
  slot, and arrows that move the tapped widget a slot at a time. A + opens a picker of the installed widgets, greying
  those with no room there; a tapped widget offers the sizes it supports and Delete widget.
- A widget at full size makes the scene a full screen scene; shrinking it makes the scene combined again.
- Edits stay in the editor until Add or Save, which the Deck saves whole or not at all; ✕ drops them. Deleting a scene
  asks first.
- A save the device refuses keeps the editor and its changes, and says why: the Deck is busy, it runs as many widgets as
  it can, a widget is no longer installed or cannot be that size, the widgets do not fit the screen, or the change could
  not be saved.
- Changes made in the web UI, and widgets installed or removed, show in the list at once. Saving over a scene changed
  elsewhere since the editor opened is refused: the editor shows the scene as it is now and says so, and the owner makes
  the change again.

### See only the controls the device supports

> As a user, I want the tray to show only controls my device actually has so that nothing on screen is a dead end.

- Devices without sound hardware show no volume controls.
- Devices whose Wi-Fi is not managed directly by the system show no Wi-Fi button.
- Devices without alarms show no Alarms in Settings.
- Devices without a slot grid show no Scenes in Settings.
- The available controls are decided by the device itself; the tray never guesses.

## Constraints

- The tray renders above all scenes and widgets; only one instance exists.
- Restart and Wi-Fi actions are never a single tap: the Deck asks first, and the other devices require the hold.
- Bluetooth is out of scope, and so is choosing an alarm's sound or name on the Deck: the web UI keeps those.
