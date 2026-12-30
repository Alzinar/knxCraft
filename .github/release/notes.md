Test build of KnxCraft.

- `KnxCraft` (`knxcraft` on Windows and Linux) is the graphical app. It opens an ETS project, also with a
  password, and edits its parameters, group addresses and links. ETS cannot import the edited project.
  It can program some devices, and shows what will change before it writes anything. Links have only
  been tried with a simulated device so far.
- `knx-report` writes the device settings of an ETS project as a searchable HTML page
- `export_groups` writes the group addresses of an ETS project as a file that ETS can import

Work on copies of your ETS projects.

## macOS

The download runs on Macs with Apple silicon and with Intel processors. It is not
notarized by Apple, so macOS blocks it until you remove the download mark.

1. Download the `macos-universal` file. If Safari has not unpacked it, double-click it.
2. Run this in the Terminal:

```
cd ~/Downloads/knxcraft-*-macos-universal
xattr -dr com.apple.quarantine .
open KnxCraft.app
```

After that, you can also start the app with a double-click.

The command-line tools run in the same folder, with the path of your project copy:

```
./knx-report ~/Downloads/my-project.knxproj --language en --output settings.html
open settings.html
```

The page can contain passwords and PINs that are set in devices.
