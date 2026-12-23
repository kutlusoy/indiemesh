#include "background.h"

#include <QColor>
#include <QCoreApplication>
#include <QDir>
#include <QFile>
#include <QFont>
#include <QPainter>
#include <QPixmap>
#include <QSettings>
#include <QStandardPaths>

namespace background {
QIcon icon(bool darkScheme) {
    QIcon icon;
    for (const int size : {16, 24, 32, 48, 64, 128, 256}) {
        QPixmap pixmap(size, size);
        pixmap.fill(Qt::transparent);
        QPainter p(&pixmap);
        p.setRenderHint(QPainter::Antialiasing);
        p.setPen(Qt::NoPen);
        p.setBrush(darkScheme ? QColor(0xee, 0xee, 0xee) : QColor(0x44, 0x44, 0x44));
        p.drawRoundedRect(QRectF(0, 0, size, size), size * 0.2, size * 0.2);
        p.setPen(darkScheme ? QColor(0x33, 0x33, 0x33) : QColor(0xff, 0xff, 0xff));
        QFont font;
        font.setBold(true);
        font.setPixelSize(static_cast<int>(size * 0.55));
        p.setFont(font);
        p.drawText(QRectF(0, 0, size, size), Qt::AlignCenter, QStringLiteral("IM"));
        p.end();
        icon.addPixmap(pixmap);
    }
    return icon;
}

namespace {
QString program() { return QCoreApplication::applicationFilePath(); }

#if defined(Q_OS_WIN)
const char *kRun = "HKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Run";
#elif defined(Q_OS_MACOS)
QString entryPath() {
    return QDir::home().filePath(QStringLiteral("Library/LaunchAgents/com.kutlusoy.indiemesh.plist"));
}
#else
QString entryPath() {
    return QStandardPaths::writableLocation(QStandardPaths::ConfigLocation) +
           QStringLiteral("/autostart/indiemesh.desktop");
}
#endif
}  // namespace

bool autostart() {
#if defined(Q_OS_WIN)
    return QSettings(QString::fromLatin1(kRun), QSettings::NativeFormat).contains(QStringLiteral("IndieMesh"));
#else
    return QFile::exists(entryPath());
#endif
}

bool setAutostart(bool on) {
#if defined(Q_OS_WIN)
    QSettings run(QString::fromLatin1(kRun), QSettings::NativeFormat);
    if (on) {
        run.setValue(QStringLiteral("IndieMesh"),
                     QStringLiteral("\"%1\" --background").arg(QDir::toNativeSeparators(program())));
    } else {
        run.remove(QStringLiteral("IndieMesh"));
    }
    run.sync();
    return run.status() == QSettings::NoError;
#else
    const QString path = entryPath();
    if (!on) return !QFile::exists(path) || QFile::remove(path);
    QDir().mkpath(QFileInfo(path).absolutePath());
    QFile file(path);
    if (!file.open(QIODevice::WriteOnly | QIODevice::Truncate | QIODevice::Text)) return false;
#if defined(Q_OS_MACOS)
    const QString text =
        QStringLiteral("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n"
                       "<plist version=\"1.0\"><dict>\n"
                       "<key>Label</key><string>com.kutlusoy.indiemesh</string>\n"
                       "<key>ProgramArguments</key><array><string>%1</string><string>--background</string></array>\n"
                       "<key>RunAtLoad</key><true/>\n"
                       "</dict></plist>\n")
            .arg(program());
#else
    const QString text = QStringLiteral(
                             "[Desktop Entry]\nType=Application\nName=IndieMesh\n"
                             "Exec=\"%1\" --background\nTerminal=false\nX-GNOME-Autostart-enabled=true\n")
                             .arg(program());
#endif
    return file.write(text.toUtf8()) >= 0;
#endif
}
}  // namespace background
