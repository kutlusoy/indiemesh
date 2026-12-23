#pragma once
#include <QDateTime>
#include <QTimer>
#include <QWidget>

#include "controlclient.h"
#include "strings.h"

class QLineEdit;
class QPlainTextEdit;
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

    const ControlClient &client_;
    const Strings &strings_;
    QString address_;
    QString name_;
    bool room_;
    QPlainTextEdit *log_;
    QLineEdit *input_;
    QPushButton *send_, *clear_, *share_;
    QTimer timer_;
    int shown_ = -1;
};
