Test build of the KnxCraft command-line tools. There is no graphical app yet.

- `knx-report` writes the device settings of an ETS project as a searchable HTML page
- `export_groups` writes the group addresses of an ETS project as a file that ETS can import

Work on copies of your ETS projects.

## macOS

The download runs on Macs with Apple silicon and with Intel processors. It is not
notarized by Apple, so macOS blocks it until you remove the download mark. In the
Terminal:

```
cd ~/Downloads
tar -xzf knxcraft-*-macos-universal.tar.gz
xattr -dr com.apple.quarantine knxcraft-*-macos-universal
cd knxcraft-*-macos-universal
./knx-report my-project.knxproj --language en --output settings.html
open settings.html
```

If Safari has already unpacked the download, use `tar -xf` with the `.tar` file, or skip
that line if there is only a folder.
