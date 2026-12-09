# Photo Frame Widget

The Photo Frame widget shows the user's own photos one after another, each shown whole or filling the widget. The photos
are uploaded from the web app, as described in [Widget Pictures](../widget-pictures.md), so the slideshow needs no
online album and no network.

## User stories

### Show my photos as a slideshow

> As a Deck user, I want the Deck to show my own photos one after another, so that it carries pictures I care about.

- *Photos* holds up to 300 photos, added several at once. The slideshow shows them in the list's order and starts over
  after the last one.
- *Interval (seconds)* sets how long each photo stays up, from 5 seconds to a day. It defaults to 30 seconds.
- The photo on screen stays up until the next one is ready, and each photo's interval counts from the moment it appears.
  So the time a photo takes to load never cuts it short.
- While the first photo loads, the widget says *Loading the photos*.

### Choose how my photos fit

> As a Deck user, I want to choose between seeing each photo whole and filling the widget with it, so that the frame
> suits both my photos and where the widget sits.

- *Sizing* offers *Fit — whole image*, the default, and *Fill — crop to edges*. Neither stretches a photo.
- Fit shows the whole photo, centred, with black bands where its shape differs from the widget's.
- Fill covers the whole widget. What does not fit the widget's shape is cropped equally from both sides, or from the top
  and the bottom.
- Changing *Sizing* keeps the slideshow on the photo on screen. It says *Loading the photos* while that photo loads
  again at the new fit.

### Find where to add my photos

> As a Deck user, I want an empty photo frame to tell me where to upload my photos, so that I can fill it without
> looking up how.

- With no photos set, the widget says *Upload your photos in the Deck web app*, followed by the Wi-Fi network the Deck
  is on and the web app's address.
- Where the widget has room, a QR code beside or above the text opens the web app on a phone on the same network.
- The smallest widget size has no room for the QR code or the network: it says *Add photos in the Deck web app*,
  followed by the address.
- While the Deck has no address on its network, the widget leaves out the address and the QR code, and fills them in as
  soon as the Deck has one. The network line likewise waits until the Deck knows its network.

### Step through the photos by hand

> As a Deck user, I want to step back and forward through my photos, so that I can look again at one that just went by
> or skip ahead.

- A tap shows an overlay for five seconds and gives the photo on screen its full interval again. It does not change the
  photo.
- While the overlay shows, a tap on the right half steps to the next photo and a tap on the left half to the one before.
  Each tap keeps the overlay up for another five seconds.
- The overlay shows a back and a forward arrow at the sides, and where the slideshow is along the bottom edge: one
  segment per photo, with the current one highlighted, for up to 15 photos, and a count such as *6 / 30* for more.
- A photo reached by a tap usually appears at once in less detail, and sharpens as soon as it has loaded in full.
- While a finger stays on the widget, the photo and the overlay stay as they are, so the tap acts on what the finger
  went down on.
- With a single photo there is nothing to step to, and a tap shows no overlay.

### Keep my place when I edit the photos

> As a Deck user, I want the slideshow to keep its place when I change the photos, so that an edit does not send it back
> to the start.

- After photos are added, the frame shows the first photo added, so a fresh upload is on screen straight away.
- After other photos are removed or reordered, the photo on screen stays up and its interval goes on.
- When the photo on screen is removed, the one that followed it takes its turn.
- Changing only the interval leaves the photo on screen, and the time it has been up counts towards the new interval. So
  when the photo has already been up for longer, the next photo follows at once.

### Skip a photo that cannot be shown

> As a Deck user, I want the slideshow to go on when one of my photos cannot be shown, so that one bad file does not
> stop the frame.

- A photo the device cannot open or decode is left out, and the slideshow goes on with the others. The photo is tried
  again the next time the photos are changed.
- When none of the photos can be shown, the widget says *The photos cannot be shown*.

### Pick up where it left off

> As a Deck user, I want the slideshow to carry on when its scene comes back, so that switching scenes does not reset
> it.

- The frame lets go of its photos while it is off screen and loads them again when it returns. It says *Loading the
  photos* until the photo on screen is back.
- The time away counts towards the photo's interval, but the time spent loading it again does not. After a short time
  away the photo finishes its interval. After a longer one the frame moves on by one photo, not by the number of
  intervals that passed.

## Constraints

- At most 300 photos per widget, uploaded as described in [Widget Pictures](../widget-pictures.md).
- The interval is 5 to 86,400 seconds.
- One *Sizing* applies to every photo in the widget.
- Renders at all four widget sizes on BMC100 and in BMM101's own frame. Rectangular viewports only.
- The photos are stored on the device, so the widget works without a network connection.
