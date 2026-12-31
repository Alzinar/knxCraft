Test build of KnxCraft.

- `KnxCraft` (`knxcraft` on Windows and Linux) is the graphical app. It opens an ETS project, also with a
  password, and edits its parameters, group addresses and links. ETS cannot import the edited project.
  It can also create a project, and add rooms and devices from product files (`.knxprod`).
  It can program some devices, and shows what will change before it writes anything. Links have only
  been tried on one type of push button so far, and new devices only on a simulated bus.
- `knx-report` writes the device settings of an ETS project as a searchable HTML page
- `export_groups` writes the group addresses of an ETS project as a file that ETS can import

Work on copies of your ETS projects.

## macOS

The app runs on Macs with Apple silicon and with Intel processors. It is not notarized by
Apple, so macOS blocks it until you remove the download mark.

1. Open the `macos-universal.dmg` file and drag KnxCraft to Applications.
2. Run this in the Terminal, also after each update:

```
xattr -dr com.apple.quarantine /Applications/KnxCraft.app
```

After that, start KnxCraft like any other app.

The command-line tools are in the `macos-universal.zip` file. If Safari has not unpacked it,
double-click it. Then run this, with the path of your project copy:

```
cd ~/Downloads/knxcraft-*-macos-universal
xattr -dr com.apple.quarantine .
./knx-report ~/Downloads/my-project.knxproj --language en --output settings.html
open settings.html
```

The page can contain passwords and PINs that are set in devices.

## Windows

Open the `windows-x64.msi` file. It installs KnxCraft for all users, replaces an older version
and adds it to the Start menu. It is not signed, so Windows may warn about it. If it does,
choose **More info** and **Run anyway**. The installer needs administrator rights.

The `windows-x64.zip` file contains the app and the command-line tools without an installer.
