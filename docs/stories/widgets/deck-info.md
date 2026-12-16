# Deck Info Widget

The Deck Info widget tells an owner where to set up the Deck and how to reach its controls.

## User stories

### Find where to set up my widgets

> As a customer who finished the Deck's setup on the Deck itself, I want the Deck to show me where its web app is, so
> that I know where to choose what it shows.

- The widget says *Make the Deck yours!* and *Choose what it shows from your phone or computer*, followed by the web
  app's address, such as `http://192.168.1.42`.
- Where the widget has room, a QR code beside or above the text opens the web app on a phone on the same network.
- The smallest widget size has no room for the QR code; the address stays, to type in.
- The address and the QR code follow the Deck's address when it changes.
- While the Deck has no address, the widget says *Connect the Deck to Wi-Fi to choose what it shows* in place of the
  address and the QR code, and fills them in as soon as the Deck has one.

### Learn how to reach the controls

> As a Deck user, I want the Deck to tell me how to open its controls, so that I can set an alarm without looking it up.

- Below the address, the widget says *Need to set up an alarm? **Swipe down** from the top of the screen to open the
  controls.*, with *Swipe down* in bold as on the hint shown after each boot.
- On the smaller widget sizes the line ends sooner: *…from the top of the screen.*, and on the smallest *…from the top.*
- The line stays while the Deck has no address, since the swipe works without a network.

## Constraints

- Renders at all four widget sizes on BMC100. Not offered on the BMM screens, which have no alarms.
- Has no settings and makes no network requests.
