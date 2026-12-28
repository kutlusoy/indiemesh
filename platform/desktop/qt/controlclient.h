#pragma once
#include <QList>
#include <QMap>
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
    bool repair = false;
    int unread = 0;
    // Seconds since the contact was last connected; -1 when never or online now.
    qint64 ago = -1;
};

// One line of the message list: the newest message of a conversation.
struct Conversation {
    QString address;
    qint64 timeMs = 0;
    int flags = 0;  // 1 sent by me, 2 delivered, 4 ping
    int unread = 0;
    QString preview;
    // A room of the message list: its id is `address`, its name is here.
    bool room = false;
    QString name;
};

struct Home {
    bool valid = false;
    QString statusKey;
    QString address;
    QString nick;
    QString shortName;
    bool backupDue = false;
    bool relay = true;
    bool bridge = false;
    bool expert = false;
    QList<Contact> contacts;
    // Contact requests: address, the name they suggest, their message.
    QList<QStringList> requests;
    int unread = 0;
};

class ControlClient {
public:
    explicit ControlClient(const QString &dataDir) : dir_(dataDir) {}
    // The data folder of the current user, as the node chooses it.
    static QString defaultDataDir();
    QString dataDir() const { return dir_; }

    // One request; false when no node answers.
    bool request(const QStringList &fields, QString *answer) const;
    QStringList listOf(const QStringList &command) const;
    bool running() const;
    Home home() const;
    QList<Conversation> chats() const;
    Note add(const QString &address, const QString &name) const;
    Note simple(const QString &command, const QString &address, const QString &extra = QString()) const;
    Note backupDone() const;
    void backupLater() const;
    QString recoveryCode() const;
    void setSettings(bool bridge, bool expert) const;
    void setRelay(bool on) const;
    Note setNick(const QString &nick) const;
    // People in reach who are no contacts: address, TAB, the name they suggest.
    QStringList nearby() const;
    QStringList population(const QString &address) const;
    void quit() const;

    static Note parseNote(const QString &answer);
    static Home parseHome(const QString &answer);

private:
    QString dir_;
};
