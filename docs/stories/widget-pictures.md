# Widget Pictures

A widget can ask for a picture, or for a list of them, in its settings. The user uploads the pictures straight from the
web app on a computer or a phone, and the widget shows them without the user hosting them anywhere online.

## User stories

### Give a widget a picture

> As a Deck user, I want to upload a picture into a widget's settings so the widget shows my own picture.

- A picture setting shows a drop zone. Dropping a picture on it, or clicking it to open the file picker, uploads the
  picture and shows its thumbnail above the drop zone.
- Dropping or picking another picture replaces it; a remove button next to the thumbnail clears an optional picture.
- Pictures start uploading as soon as they are added, two at a time, and the others wait at 0 % for their turn. Once
  every upload has finished, the Deck previews the pictures live like any other setting change; saving the settings
  keeps them, and cancelling restores the pictures the widget had.
- Cancelling, or removing or replacing a picture before its upload finishes, stops that upload, so it holds up no other
  settings.

### Give a widget a list of pictures

> As a Deck user, I want to add several pictures at once to a widget that shows a list of them, such as a photo frame,
> so I do not have to add them one by one.

- A list whose rows each hold one required picture has one drop zone for the whole list, and its file picker takes
  several files. Each picture becomes a row with its thumbnail; the row's other settings start at their defaults.
- Under the drop zone, a line says which dropped picture is being prepared, then how many of the pictures added to the
  list the Deck has stored so far, and another says how many files were not added to the device, so a long list shows
  its progress without scrolling to its rows.
- Pictures beyond the number the list allows are not added, and the web app says how many were left out.
- A file that is not a JPEG or PNG takes no place from the pictures dropped with it. It gets a row saying why where the
  list has room left after them; otherwise the web app says how many such files were not added.
- Rows can be reordered and removed like the rows of any list. To change a row's picture, the user removes the row and
  adds the new picture.
- When a row's one picture is optional, the list adds rows with an Add button like any other list, and each row has a
  picture setting of its own.
- A row that holds several pictures shows a slot for each. Clicking a slot, or dropping a picture on it, fills or
  replaces that picture; an optional picture's slot has a button that clears it.

### Get the picture right on the display

> As a Deck user, I want a picture I took on my phone to look right on the Deck.

- A photo shows upright, however the phone was held when it was taken.
- The browser shrinks the picture to the Deck's display size before uploading it, so the device never has to handle a
  full-size camera original.
- The stored picture is a JPEG made from the pixels alone: the photo's location and other camera data are not stored on
  the device.
- Transparent areas of a PNG show black.

### Know why a picture was refused

> As a Deck user, I want to see why a picture could not be added so I know what to try instead.

- A refused picture shows the reason in its own place in the form: the file is not a JPEG or PNG, it is too large or has
  too many pixels, the device has no space left for pictures, the picture could not be read or uploaded, or the sign-in
  session ended.
- A browser that hides canvas data from the page, as Firefox can with its fingerprinting protection, is caught before
  anything is uploaded. The message asks the user to allow canvas data for the site and add the picture again, instead
  of storing a picture of random noise.
- A refused picture leaves the other pictures in the form, the saved pictures and the widget's saved settings as they
  were.

### Keep the device tidy

> As a Deck user, I want pictures I no longer use to be removed from the device so they do not fill it up.

- The same picture is stored once, however many widgets use it and from whichever browser it was uploaded.
- A picture that no saved widget uses is deleted from the device, but never within a day of its upload, so settings
  still being edited can be saved with it.
- Saving settings that add a picture the device no longer holds is refused. A picture the settings already used stays in
  them, so the widget can still be moved, and its scene copied, after the device lost the picture.

## Constraints

- Only JPEG and PNG files can be picked.
- A picture is at most 4 MiB and 4,194,304 pixels once the browser has prepared it, and all uploaded pictures together
  take at most 256 MiB on the device. A picture that would leave less than 100 MiB free on the device is refused as
  well, so pictures always leave that room for widgets and updates.
- Only widgets that declare a picture setting offer this; the settings of other widgets are unchanged.
