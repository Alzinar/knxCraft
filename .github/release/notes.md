Test build of the KnxCraft command-line tools. There is no graphical app yet.

- `knx-report` writes the device settings of an ETS project as a searchable HTML page
- `export_groups` writes the group addresses of an ETS project as a file that ETS can import

Work on copies of your ETS projects.

## macOS

The download runs on Macs with Apple silicon and with Intel processors. It is not
notarized by Apple, so macOS blocks it until you remove the download mark.

1. Download the `macos-universal` file. If Safari has not unpacked it, double-click it.
2. Run this in the Terminal, with the path of your project copy:

```
cd ~/Downloads/knxcraft-*-macos-universal
xattr -dr com.apple.quarantine .
./knx-report ~/Downloads/my-project.knxproj --language en --output settings.html
open settings.html
```

The page can contain passwords and PINs that are set in devices.
