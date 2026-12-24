# Privacy

*[På svenska](integritet.md)*

Applies from version 0.3. Glimt is made for reading sensitive documents.

**Glimt sends nothing.** No documents, no text, no file names and no statistics. There are no accounts, no cloud service and no automatic update check.

## When something can leave the computer

Only when you do one of these things yourself:

- **Open a link.** Glimt first shows the whole address and then hands it to your browser or mail program.
- **Copy text.** The text goes to the computer's clipboard, where other programs on the computer can read it. Glimt asks the system not to share it with your other devices, unless you have turned that on in the settings. The system then sends it: Universal Clipboard on macOS, Microsoft's cloud service on Windows. On Windows it can remain in the clipboard history (Win+V) on the computer, if you have turned that on.
- **Print.** Glimt hands the pages to the system once you have chosen a printer and confirmed in the system's dialog. After that Glimt does not control what happens: a network printer gets the pages over the network, and the system, the printer or a print server may keep them for a while. The queues get the name "Document from Glimt", not the file name. If you choose in the dialog to save as PDF or to send the pages on, the system does that.

A file in a folder that is synced, for example by OneDrive or iCloud, is synced by that program. Glimt cannot affect that.

## What Glimt saves

Documents and their text are never saved. The following is saved in small text files that can be read in any text editor:

| | Windows | macOS |
|---|---|---|
| What you have chosen in the settings | `%APPDATA%\Glimt\glimt.conf` | `~/Library/Application Support/Glimt/glimt.conf` |
| Open tabs and the eight most recent files (paths), your place in the 200 most recent files, bookmarks and their names, the position of the window and the sidebar | `%LOCALAPPDATA%\Glimt\history.conf` | the same file |

- At some workplaces the first folder on Windows is copied to a server, so no documents are mentioned there. The second stays on the computer. Version 0.2.1 and earlier kept everything in the first; it is moved the first time a newer version starts. Glimt does not remove copies that already exist on a server or in a backup.
- Reading places are saved without file names, with a checksum of the path. Someone who already knows a path can work out whether the file has been read.
- Bookmarks are saved in the same way, without file names. **Names that you give a bookmark yourself are saved as plain text.** Bookmarks are never written to the PDF file. In an attachment from a mail program they exist only until the tab is closed.
- Recent files, reading places and reopening of tabs can each be turned off in the settings. What was saved is then removed.
- **Clear history** in the settings removes recent files, reading places and all bookmarks. If there are any bookmarks, Glimt asks first. Documents that are open at the time are not noted until they are opened again, but the tabs are kept until you close them. The time of the clearing is saved, so that another open Glimt window does not write the old history back.
- **Delete everything:** quit Glimt and delete the folder or folders.
- macOS itself saves a few details about the system's dialogs, among them the last folder in the Open dialog, in `~/Library/Preferences/io.github.johanbrunsten.glimt.plist`.

An attachment dragged from a mail program is read straight into memory on Windows. On macOS the mail program writes it to a private temporary folder, which Glimt deletes as soon as the file has been read.

## How it is secured

- The program contains no code for networking. Every version is checked automatically, and stopped otherwise.
- **macOS:** Glimt also asks the system to deny the program network access, the first thing it does when it starts. This cannot be undone while the program is running. There is one exception: the computer's own print service (`/private/var/run/cupsd`), which is only used when you print.
- **Windows:** has no equivalent that a program can turn on by itself. If you want a block there too, add a firewall rule (see below).
- **Crash reports on Windows:** Glimt ends itself in most crashes, so that no report is made. A few unusual kinds cannot be caught. For those Glimt asks Windows to leave out the part of memory where documents are, but small remnants may be included.
- **Crash reports on macOS** describe where in the program the error occurred and normally do not contain the text of the document. They are sent to Apple only if you have chosen that in the system settings.

The computer's swap file and hibernation file can contain parts of the memory of any program. Protect them with disk encryption (BitLocker or FileVault).

## For organizations

Requires an administrator.

### Turning features off

The value 0 (false) turns the feature off. The user sees in the settings that the organization has turned it off, and what was saved is removed the next time Glimt starts. Other values change nothing: a policy can only make Glimt stricter. If a value cannot be read, the feature counts as turned off.

| Name | Turns off |
|---|---|
| `ShareCopiedText` | sharing copied text with other devices |
| `RecentFiles` | the list of recent files |
| `ReadingPositions` | saved reading places |
| `ReopenTabs` | saving tabs and opening them again |
| `Bookmarks` | saving bookmarks (they work until the tab is closed) |
| `Print` | printing (said when somebody tries to print) |

**Windows:** DWORD values in `HKLM\SOFTWARE\Policies\Glimt`, for example:

```powershell
reg add "HKLM\SOFTWARE\Policies\Glimt" /v ShareCopiedText /t REG_DWORD /d 0 /f
```

Sharing is also off if Windows' own policy `AllowCrossDeviceClipboard` is 0.

**macOS:** managed preferences (MDM) for `io.github.johanbrunsten.glimt`, with the same names and boolean values.

### Network and crash reports on Windows

Change the path to where `glimt.exe` is.

Deny Glimt network access in Windows Firewall:

```powershell
New-NetFirewallRule -DisplayName "Glimt: no network" -Direction Outbound -Program "C:\Program Files\Glimt\glimt.exe" -Action Block
```

Turn off all crash reports for Glimt:

```powershell
reg add "HKLM\SOFTWARE\Microsoft\Windows\Windows Error Reporting\ExcludedApplications" /v glimt.exe /t REG_DWORD /d 1 /f
```
