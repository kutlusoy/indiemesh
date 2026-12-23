#pragma once
#include <QIcon>

// Running in the background without administrator rights (doc/IM-Clients.md):
// the "IM" mark for the window and the tray, and the per user login entry.
namespace background {
// Light on dark or dark on light, following the colour scheme.
QIcon icon(bool darkScheme);
bool autostart();
// Writes or removes the login entry that starts `indiemesh-gui --background`.
bool setAutostart(bool on);
}  // namespace background
