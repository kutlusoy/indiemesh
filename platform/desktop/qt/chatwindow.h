#pragma once
#include <QDateTime>
#include <QTimer>
#include <QHash>
#include <QImage>
#include <QWidget>

class QDragEnterEvent;
class QDropEvent;

#include "controlclient.h"
#include "strings.h"

class QLineEdit;
class QListWidget;
class QPlainTextEdit;
class QTextEdit;
class QPushButton;

// One conversation in a window of its own: the log of `chat-log`, an input
// line and Send. The text of the node decides what is shown.
class ChatWindow : public QWidget {
public:
    ChatWindow(const ControlClient &client, const Strings &strings, const QString &address, const QString &name, bool room = false);
    void applyTexts();
    void reload();

private:
    void send();
    void clear();
    void sendFile(const QString &path);
    void stage(const QString &path);
    QString thumbnail(const QString &id, const QString &name, const QString &state);
    void reloadFiles();
    void fileAction(const QString &command);
    void dragEnterEvent(QDragEnterEvent *event) override;
    void dropEvent(QDropEvent *event) override;

    const ControlClient &client_;
    const Strings &strings_;
    QString address_;
    QString name_;
    bool room_;
    QTextEdit *log_;
    QString shownHtml_;
    QLineEdit *input_;
    QPushButton *send_, *clear_, *share_, *attach_, *ping_, *accept_, *decline_, *save_;
    QListWidget *files_;
    QListWidget *tray_;
    QList<QPair<qint64, QString>> fileLog_;
    QHash<QString, QString> thumbs_;
    QHash<QString, QImage> images_;
    QTimer timer_;
    int shown_ = -1;
};
