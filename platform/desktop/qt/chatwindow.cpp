#include "chatwindow.h"

#include <QClipboard>
#include <QGuiApplication>
#include <QHBoxLayout>
#include <QLineEdit>
#include <QMessageBox>
#include <QPlainTextEdit>
#include <QPushButton>
#include <QScrollBar>
#include <QVBoxLayout>

namespace {
QString escape(const QString &text) {
    QString out;
    for (const QChar c : text) {
        if (c == QLatin1Char('\\')) out += QStringLiteral("\\\\");
        else if (c == QLatin1Char('\n')) out += QStringLiteral("\\n");
        else if (c == QLatin1Char('\t')) out += QStringLiteral("\\t");
        else if (c != QLatin1Char('\r')) out += c;
    }
    return out;
}

QString unescape(const QString &text) {
    QString out;
    for (int i = 0; i < text.size(); ++i) {
        if (text.at(i) == QLatin1Char('\\') && i + 1 < text.size()) {
            const QChar n = text.at(++i);
            out += n == QLatin1Char('n') ? QLatin1Char('\n') : n == QLatin1Char('t') ? QLatin1Char('\t') : n;
        } else {
            out += text.at(i);
        }
    }
    return out;
}
}  // namespace

ChatWindow::ChatWindow(const ControlClient &client, const Strings &strings, const QString &address, const QString &name, bool room)
    : client_(client), strings_(strings), address_(address), name_(name), room_(room) {
    setAttribute(Qt::WA_DeleteOnClose, false);
    resize(420, 520);
    setObjectName(QStringLiteral("page"));
    log_ = new QPlainTextEdit;
    log_->setReadOnly(true);
    input_ = new QLineEdit;
    send_ = new QPushButton;
    clear_ = new QPushButton;
    share_ = new QPushButton;
    share_->setVisible(room_);
    auto *row = new QHBoxLayout;
    row->addWidget(input_, 1);
    row->addWidget(send_);
    auto *column = new QVBoxLayout(this);
    column->setContentsMargins(16, 16, 16, 16);
    column->setSpacing(10);
    send_->setProperty("primary", true);
    clear_->setProperty("ghost", true);
    share_->setProperty("ghost", true);
    column->addWidget(log_, 1);
    column->addLayout(row);
    column->addWidget(share_);
    column->addWidget(clear_);
    connect(send_, &QPushButton::clicked, this, [this] { send(); });
    connect(input_, &QLineEdit::returnPressed, this, [this] { send(); });
    connect(clear_, &QPushButton::clicked, this, [this] { clear(); });
    connect(share_, &QPushButton::clicked, this, [this] {
        QString answer;
        if (!client_.request({QStringLiteral("room-invite"), address_}, &answer)) return;
        const int at = answer.indexOf(QStringLiteral("invite="));
        if (at >= 0) QGuiApplication::clipboard()->setText(answer.mid(at + 7).trimmed());
    });
    connect(&timer_, &QTimer::timeout, this, [this] { if (isVisible()) reload(); });
    timer_.start(2000);
    applyTexts();
    reload();
}

void ChatWindow::applyTexts() {
    setWindowTitle(name_);
    input_->setPlaceholderText(strings_.get(QStringLiteral("simple.chat.hint")));
    send_->setText(strings_.get(QStringLiteral("simple.chat.send")));
    clear_->setText(strings_.get(room_ ? QStringLiteral("simple.room.leave") : QStringLiteral("simple.chat.clear")));
    share_->setText(strings_.get(QStringLiteral("simple.room.share")));
    reload();
}

void ChatWindow::send() {
    const QString text = input_->text().trimmed();
    if (text.isEmpty()) return;
    QString answer;
    if (!client_.request({room_ ? QStringLiteral("room-send") : QStringLiteral("chat-send"), address_, escape(text)}, &answer)) return;
    const Note note = ControlClient::parseNote(answer);
    if (!note.ok) {
        QMessageBox::warning(this, QStringLiteral("IndieMesh"), strings_.format(note.key, note.args));
        return;
    }
    input_->clear();
    reload();
}

void ChatWindow::clear() {
    QMessageBox box(this);
    const QString action = strings_.get(room_ ? QStringLiteral("simple.room.leave") : QStringLiteral("simple.chat.clear"));
    box.setText(action + QStringLiteral(": ") + name_);
    QPushButton *yes = box.addButton(action, QMessageBox::AcceptRole);
    box.addButton(strings_.get(QStringLiteral("simple.expert.cancel")), QMessageBox::RejectRole);
    box.exec();
    if (box.clickedButton() != yes) return;
    QString answer;
    client_.request({room_ ? QStringLiteral("room-leave") : QStringLiteral("chat-clear"), address_}, &answer);
    if (room_) {
        close();
        return;
    }
    reload();
}

void ChatWindow::reload() {
    QString answer;
    if (!client_.request({room_ ? QStringLiteral("room-log") : QStringLiteral("chat-log"), address_, QStringLiteral("0")}, &answer)) return;
    QStringList out;
    int count = 0;
    for (const QString &line : answer.split(QLatin1Char('\n'))) {
        const QStringList f = line.split(QLatin1Char('\t'));
        if (f.size() < (room_ ? 6 : 5) || f.at(0) != QLatin1String("msg")) continue;
        const int flags = f.at(2).toInt();
        const bool mine = (flags & 1) != 0;
        const QString body = room_ && !mine ? f.at(4) + QStringLiteral(": ") + unescape(f.at(5)) : unescape(f.at(room_ ? 5 : 4));
        const QString mark = !mine || room_ ? QString() : (flags & 2) ? QStringLiteral(" \u2713") : QStringLiteral(" \u2026");
        const QString time = QDateTime::fromMSecsSinceEpoch(f.at(3).toLongLong()).toString(QStringLiteral("HH:mm"));
        out << QStringLiteral("%1 %2  %3%4").arg(mine ? QStringLiteral(">") : QStringLiteral("<"), body, time, mark);
        ++count;
    }
    if (count > 0 && isActiveWindow()) {
        QString ignored;
        client_.request({room_ ? QStringLiteral("room-read") : QStringLiteral("chat-read"), address_}, &ignored);
    }
    if (count == 0) out << strings_.get(QStringLiteral("simple.chat.empty"));
    const QString text = out.join(QStringLiteral("\n\n"));
    if (text == log_->toPlainText()) return;
    log_->setPlainText(text);
    if (count != shown_) {
        shown_ = count;
        log_->verticalScrollBar()->setValue(log_->verticalScrollBar()->maximum());
    }
}
