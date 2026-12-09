# Quickstart for Linux and Android

Create a Hive on Linux, join it on Android, and open a sample file from the shared drive. This walkthrough uses S3-Hive `v0.1.1`, an x86-64 Linux computer with a desktop session, and an Android 8.0 or newer phone. Connect both devices to the same trusted local network and keep the Linux app running during the test.

## 1. Install the apps

Download the Linux package and Android APK from the [v0.1.1 release](https://github.com/samarthmahendraneu/s3-hive/releases/tag/v0.1.1). The filenames use the app's `0.1.0` package version.

- **Debian or Ubuntu.** Download `s3-hive_0.1.0_amd64.deb`, then run `sudo apt install ./s3-hive_0.1.0_amd64.deb` from the download directory.
- **Portable Linux bundle.** Download `s3-hive-linux-amd64.tar.gz`, extract it, and open a terminal in `s3-hive-0.1.0-linux-amd64`. The desktop app is `./s3-fly-desktop`.
- **Android.** Download and open `S3Hive-Android-0.1.0.apk` on the phone. If Android prompts you, open **Settings** from the prompt and enable **Allow from this source** for the app opening the APK. Return to the installer and tap **Install**. [Android install instructions](https://support.google.com/pixelphone/answer/7391672#zippy=%2Cdownload-apps-from-other-sources)

To verify the download, save `SHA256SUMS.txt` beside the downloaded assets and run `sha256sum --ignore-missing -c SHA256SUMS.txt` on Linux. Check that your downloaded files show `OK`.

## 2. Create a demo Hive on Linux

Start the app with a fresh local data directory and create a text file to share.

```sh
s3hive_demo_dir=$(mktemp -d)
printf 'Hello from S3-Hive on Linux\n' > "$s3hive_demo_dir/hello-from-linux.txt"
printf 'Sample file is at %s\n' "$s3hive_demo_dir/hello-from-linux.txt"
S3_FLY_DATA_DIR="$s3hive_demo_dir/state" s3-fly-desktop
```

If you unpacked the portable bundle, use `./s3-fly-desktop` in the last command.

1. In **Everyday** mode, open **Family & Sharing**. Under **Connect Another Family Computer**, select **Create**. Enter a group name such as `Linux Android Demo` and a new shared password, then choose **Create Group**.
2. Under **Your Family Groups**, find your demo group and choose **Open**. Select **Shared Drive**, then **+ Upload**. Choose `hello-from-linux.txt` from the path printed in the terminal. Wait for the file to appear in the demo group's space.
3. Go back to **Family & Sharing**. Next to the demo group, click **Copy Invite**. Transfer that link privately to the phone. The link grants access to the demo group.

## 3. Join the Hive and open the file on Android

1. On first launch, choose **Start My Own Private Backup** to enter the app. Open **Circles**. Under **Join a Circle**, expand **Have an invite link?**, paste the link, and tap **Join From Link**.
2. After the demo circle appears, tap **Sync** on the **Circles** screen. Go to **Files**, tap the circle switcher at the top left, and choose your demo circle. Select **Shared** and, if several space chips are visible, choose the same space you opened on Linux.
3. Tap `hello-from-linux.txt` and pick an installed app that can open text files. The file should read `Hello from S3-Hive on Linux`.

The Linux desktop's **Show Pairing QR** is for linking your device identity. Use the copied group invite for this walkthrough.

## If the file doesn’t appear

- Check that Linux is still running, both devices can reach each other on the local network, and you copied the invite for the demo group.
- Confirm the file appears under **Shared Drive** in that group on Linux, then tap **Sync** on Linux and Android. Reopen the matching circle and **Shared** lane on the phone.
- To share a test result, include the release, Linux distribution, Android version, and the step that worked or failed. Use sample data and keep your invite link and password private. [Report an issue](https://github.com/samarthmahendraneu/s3-hive/issues/new/choose)
