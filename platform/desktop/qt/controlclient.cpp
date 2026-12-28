#include "controlclient.h"
#include <algorithm>
#include <limits>

#include <QDir>
#include <QFile>
#include <QStandardPaths>
#include <QTcpSocket>

QString ControlClient::defaultDataDir() {
    const QByteArray forced = qgetenv("INDIEMESH_DIR");
    if (!forced.isEmpty()) return QString::fromLocal8Bit(forced);
#if defined(Q_OS_WIN)
    return QDir(QString::fromLocal8Bit(qgetenv("APPDATA"))).filePath(QStringLiteral("IndieMesh"));
#elif defined(Q_OS_MACOS)
    return QDir::home().filePath(QStringLiteral("Library/Application Support/IndieMesh"));
#else
    const QByteArray xdg = qgetenv("XDG_DATA_HOME");
    const QString base = xdg.isEmpty() ? QDir::home().filePath(QStringLiteral(".local/share"))
                                       : QString::fromLocal8Bit(xdg);
    return QDir(base).filePath(QStringLiteral("indiemesh"));
#endif
}

static QString readLine(const QString &path) {
    QFile file(path);
    if (!file.open(QIODevice::ReadOnly)) return {};
    return QString::fromUtf8(file.readAll()).trimmed();
}

bool ControlClient::request(const QStringList &fields, QString *answer) const {
    bool portOk = false;
    const int port = readLine(QDir(dir_).filePath(QStringLiteral("control.port"))).toInt(&portOk);
    const QString token = readLine(QDir(dir_).filePath(QStringLiteral("control.token")));
    if (!portOk || token.isEmpty()) return false;
    for (const QString &f : fields)
        if (f.contains(QLatin1Char('\t')) || f.contains(QLatin1Char('\n')) || f.contains(QLatin1Char('\r'))) return false;
    QTcpSocket socket;
    socket.connectToHost(QStringLiteral("127.0.0.1"), static_cast<quint16>(port));
    if (!socket.waitForConnected(1000)) return false;
    const QString line = token + QLatin1Char('\t') + fields.join(QLatin1Char('\t')) + QLatin1Char('\n');
    socket.write(line.toUtf8());
    if (!socket.waitForBytesWritten(1000)) return false;
    QByteArray data;
    while (socket.state() != QAbstractSocket::UnconnectedState) {
        if (!socket.waitForReadyRead(3000)) break;
        data += socket.readAll();
    }
    data += socket.readAll();
    if (data.isEmpty()) return false;
    if (answer) *answer = QString::fromUtf8(data);
    return true;
}

bool ControlClient::running() const {
    QString answer;
    return request({QStringLiteral("version")}, &answer) && answer.startsWith(QLatin1String("ok"));
}

Note ControlClient::parseNote(const QString &answer) {
    Note note;
    const QStringList f = answer.trimmed().split(QLatin1Char('\t'));
    note.ok = !f.isEmpty() && f.first() == QLatin1String("ok");
    if (f.size() > 1) note.key = f.at(1);
    for (int i = 2; i < f.size(); ++i) {
        const int eq = f.at(i).indexOf(QLatin1Char('='));
        if (eq > 0) note.args.insert(f.at(i).left(eq), f.at(i).mid(eq + 1));
    }
    return note;
}

Home ControlClient::parseHome(const QString &answer) {
    Home home;
    QMap<QString, int> news;
    const QStringList lines = answer.split(QLatin1Char('\n'));
    if (lines.isEmpty() || lines.first() != QLatin1String("ok")) return home;
    for (int i = 1; i < lines.size(); ++i) {
        const QStringList f = lines.at(i).split(QLatin1Char('\t'));
        if (f.size() == 2 && f[0] == QLatin1String("status")) home.statusKey = f[1];
        else if (f.size() == 2 && f[0] == QLatin1String("address")) home.address = f[1];
        else if (f.size() == 2 && f[0] == QLatin1String("nick")) home.nick = f[1];
        else if (f.size() == 2 && f[0] == QLatin1String("short")) home.shortName = f[1];
        else if (f.size() == 2 && f[0] == QLatin1String("backup")) home.backupDue = f[1] == QLatin1String("1");
        else if (f.size() == 2 && f[0] == QLatin1String("relay")) home.relay = f[1] == QLatin1String("1");
        else if (f.size() == 2 && f[0] == QLatin1String("bridge")) home.bridge = f[1] == QLatin1String("1");
        else if (f.size() == 2 && f[0] == QLatin1String("expert")) home.expert = f[1] == QLatin1String("1");
        else if (f.size() >= 4 && f[0] == QLatin1String("request")) home.requests.append({f[1], f[2], f[3]});
        else if (f.size() >= 3 && f[0] == QLatin1String("unread")) news.insert(f[1], f[2].toInt());
        else if (f.size() >= 4 && f[0] == QLatin1String("contact")) {
            const int flags = f[3].toInt();
            Contact c{f[1], f[2], (flags & 1) != 0, (flags & 2) != 0, (flags & 4) != 0};
            if (f.size() >= 5 && !f[4].isEmpty()) c.ago = f[4].toLongLong();
            home.contacts.append(c);
        }
    }
    for (Contact &c : home.contacts) {
        c.unread = news.value(c.address, 0);
        home.unread += c.unread;
    }
    home.valid = !home.statusKey.isEmpty();
    return home;
}

QList<Conversation> ControlClient::chats() const {
    QList<Conversation> list;
    QString answer;
    if (!request({QStringLiteral("chats")}, &answer)) return list;
    for (const QString &line : answer.split(QLatin1Char('\n'))) {
        const QStringList f = line.split(QLatin1Char('\t'));
        if (f.size() < 7 || f.at(0) != QLatin1String("chat")) continue;
        QString preview;
        const QString &raw = f.at(6);
        for (int i = 0; i < raw.size(); ++i) {
            if (raw.at(i) == QLatin1Char('\\') && i + 1 < raw.size()) {
                const QChar n = raw.at(++i);
                preview += n == QLatin1Char('n') ? QLatin1Char(' ') : n == QLatin1Char('t') ? QLatin1Char(' ') : n;
            } else {
                preview += raw.at(i);
            }
        }
        list.append({f.at(1), f.at(3).toLongLong(), f.at(4).toInt(), f.at(5).toInt(), preview, false, QString()});
    }
    QString rooms;
    if (request({QStringLiteral("rooms")}, &rooms)) {
        for (const QString &line : rooms.split(QLatin1Char('\n'))) {
            const QStringList f = line.split(QLatin1Char('\t'));
            if (f.size() < 9 || f.at(0) != QLatin1String("room")) continue;
            QString preview;
            const QString &raw = f.at(8);
            for (int i = 0; i < raw.size(); ++i) {
                if (raw.at(i) == QLatin1Char('\\') && i + 1 < raw.size()) {
                    const QChar n = raw.at(++i);
                    preview += n == QLatin1Char('n') || n == QLatin1Char('t') ? QLatin1Char(' ') : n;
                } else {
                    preview += raw.at(i);
                }
            }
            const qint64 ms = f.at(6).toLongLong();
            list.append({f.at(1), ms, f.at(7).toInt(), f.at(5).toInt(), preview, true, f.at(2)});
        }
    }
    // One list, newest first; a room nobody wrote in yet stays on top.
    std::stable_sort(list.begin(), list.end(), [](const Conversation &a, const Conversation &b) {
        return (a.timeMs == 0 ? std::numeric_limits<qint64>::max() : a.timeMs) > (b.timeMs == 0 ? std::numeric_limits<qint64>::max() : b.timeMs);
    });
    return list;
}

Home ControlClient::home() const {
    QString answer;
    if (!request({QStringLiteral("home")}, &answer)) return {};
    return parseHome(answer);
}

Note ControlClient::add(const QString &address, const QString &name) const {
    QString answer;
    if (!request({QStringLiteral("add"), address, name}, &answer)) return {false, QStringLiteral("simple.error.retry"), {}};
    return parseNote(answer);
}

Note ControlClient::simple(const QString &command, const QString &address, const QString &extra) const {
    QString answer;
    QStringList fields{command, address};
    if (!extra.isNull()) fields << extra;
    if (!request(fields, &answer)) return {false, QStringLiteral("simple.error.retry"), {}};
    return parseNote(answer);
}

Note ControlClient::backupDone() const {
    QString answer;
    if (!request({QStringLiteral("backup-done")}, &answer)) return {false, QStringLiteral("simple.error.retry"), {}};
    return parseNote(answer);
}

void ControlClient::backupLater() const {
    QString answer;
    request({QStringLiteral("backup-later")}, &answer);
}

QString ControlClient::recoveryCode() const {
    QString answer;
    if (!request({QStringLiteral("recovery-code")}, &answer) || !answer.startsWith(QLatin1String("ok\t"))) return {};
    return answer.mid(3).trimmed();
}

void ControlClient::setSettings(bool bridge, bool expert) const {
    QString answer;
    request({QStringLiteral("settings"), bridge ? QStringLiteral("1") : QStringLiteral("0"),
             expert ? QStringLiteral("1") : QStringLiteral("0")}, &answer);
}

void ControlClient::setRelay(bool on) const {
    QString answer;
    request({QStringLiteral("relay"), on ? QStringLiteral("1") : QStringLiteral("0")}, &answer);
}

Note ControlClient::setNick(const QString &nick) const {
    QString answer;
    if (!request({QStringLiteral("nick"), nick}, &answer)) return {false, QStringLiteral("simple.error.retry"), {}};
    return parseNote(answer);
}

QStringList ControlClient::nearby() const {
    return listOf({QStringLiteral("nearby")});
}

QStringList ControlClient::population(const QString &address) const {
    return listOf({QStringLiteral("population"), address});
}

QStringList ControlClient::listOf(const QStringList &command) const {
    QStringList out;
    QString answer;
    if (!request(command, &answer)) return out;
    const QStringList lines = answer.split(QLatin1Char('\n'));
    for (const QString &line : lines) {
        const QStringList f = line.split(QLatin1Char('\t'));
        if (f.size() == 3 && f[0] == QLatin1String("nearby")) out.append(f[1] + QLatin1Char('\t') + f[2]);
    }
    return out;
}

void ControlClient::quit() const {
    QString answer;
    request({QStringLiteral("quit")}, &answer);
}
