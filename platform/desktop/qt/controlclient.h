#pragma once
#include <QList>
#include <QPair>
#include <QString>
#include <QStringList>
#include <QVariantMap>

// Client of the local control channel (doc/IM-Clients.md).
struct Note {
    bool ok = false;
    QString key;
    QVariantMap args;
};

struct Contact {
    QString name;
    QString address;
    bool blocked = false;
    bool online = false;
    bool isNew = false;
};

struct Home {
    bool valid = false;
    QString statusKey;
    QString address;
    QString nick;
    bool backupDue = false;
    bool relay = true;
    bool bridge = false;
    bool expert = false;
    QList<Contact> contacts;
};

class ControlClient {
public:
    explicit ControlClient(const QString &dataDir) : dir_(dataDir) {}
    // The data folder of the current user, as the node chooses it.
    static QString defaultDataDir();
    QString dataDir() const { return dir_; }

    // One request; false when no node answers.
    bool request(const QStringList &fields, QString *answer) const;
    bool running() const;
    Home home() const;
    Note add(const QString &address, const QString &name) const;
    Note simple(const QString &command, const QString &address) const;
    Note backupDone() const;
    void backupLater() const;
    QString recoveryCode() const;
    void setSettings(bool bridge, bool expert) const;
    void setRelay(bool on) const;
    Note setNick(const QString &nick) const;
    // Address and socket of people seen on the local network.
    QStringList nearby() const;
    void quit() const;

    static Note parseNote(const QString &answer);
    static Home parseHome(const QString &answer);

private:
    QString dir_;
};
