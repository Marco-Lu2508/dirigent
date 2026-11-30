# Attachments

You can send images and text files with a prompt. Use the attach button, drag files onto the composer, or paste an image from the clipboard.

## Limits

- Images (PNG, JPEG, GIF, WebP): 10 MiB each.
- Text files (plain text, Markdown, JSON, code and similar): 256 KiB each.
- At most 8 attachments per message, and 25 MiB in total per message.

Dirigent checks these limits before upload. The server checks them again, so a file that passes here can still be refused.

## Images need an agent that accepts them

Some agents cannot read images. When the open session's agent does not accept images, image files are refused with "This agent does not accept images." Text files still work.

## Keyboard use

The attach button is a regular file control. Tab to "Attach files", press Enter or Space, and choose files in the system dialog. Drag and drop has the same effect as the button, so the button is the keyboard route for every file.

## Removing an attachment

Each file in the tray has a Remove button labelled with the file name. Removing a file before you send drops it from the draft. Files that are still uploading can also be removed.

## In the transcript

Your messages show attachments under the text. Images appear as thumbnails; select one to open the full image in a new tab. Other files appear as chips with their name and size, and select one to open or download it.
