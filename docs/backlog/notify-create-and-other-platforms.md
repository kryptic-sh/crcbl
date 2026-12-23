# Notifications: creating them, and every platform but Windows

2026-10-20

A native notification seam, asked for by lyr's owner: one API that lyr, pikr and
later apps use to create, read, update and dismiss notifications, with a
capability flag per operation. `crcbl-notify` reads and dismisses on Windows.
Creating, updating, Linux and macOS are not started; Linux needs the `zbus` edge
in [new dependencies](dependency-calls.md).

- **Linux client:** `Notify` (app name, icon, summary, body markup, actions,
  hints such as `urgency`, `image-data` and `desktop-entry`, `replaces_id`,
  timeout), `CloseNotification`, the `ActionInvoked`, `NotificationClosed` and
  `ActivationToken` signals, `GetCapabilities`, `GetServerInformation`.
- **Linux server** (how a bar reads notifications): own
  `org.freedesktop.Notifications`, receive `Notify`/`CloseNotification`, emit
  the signals, report capabilities. lyr's tested daemon in its `lyr-sources`
  crate (`notifications::linux`, on zbus 6) may be lifted. Its two findings:
  `request_name_with_flags` returns `Err(NameTaken)` rather than
  `RequestNameReply::Exists`, so that path needs a private `dbus-daemon` to
  test; and zbus stops reading a connection while a `MessageStream` on it is
  full, which deadlocks a read awaiting replies on the same connection.
- **Windows:** create through WinRT `ToastNotificationManager` (needs an
  AppUserModelID); do-not-disturb state if an API exposes it.
- **macOS:** create through `UNUserNotificationCenter` (needs a bundle). There
  is no public API to read other apps' notifications, so that fails loudly.
- **Windows, unverified:** a machine that never allowed desktop apps
  notification access; a toast with no `AppInfo` on a real store; the order of
  text elements in templates other than `ToastGeneric`.
- **Not built:** the sending app's icon (`AppDisplayInfo::GetLogo`); lyr said it
  can wait. No change stream, since `NotificationChanged` fails in an unpackaged
  process.
