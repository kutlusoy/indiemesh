#include "chatwindow.h"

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

ChatWindow::ChatWindow(const ControlClient &client, const Strings &strings, const QString &address, const QString &name)
    : client_(client), strings_(strings), address_(address), name_(name) {
    setAttribute(Qt::WA_DeleteOnClose, false);
    resize(420, 520);
    log_ = new QPlainTextEdit;
    log_->setReadOnly(true);
    input_ = new QLineEdit;
    send_ = new QPushButton;
    clear_ = new QPushButton;
    auto *row = new QHBoxLayout;
    row->addWidget(input_, 1);
    row->addWidget(send_);
    auto *column = new QVBoxLayout(this);
    column->addWidget(log_, 1);
    column->addLayout(row);
    column->addWidget(clear_);
    connect(send_, &QPushButton::clicked, this, [this] { send(); });
    connect(input_, &QLineEdit::returnPressed, this, [this] { send(); });
    connect(clear_, &QPushButton::clicked, this, [this] { clear(); });
    connect(&timer_, &QTimer::timeout, this, [this] { if (isVisible()) reload(); });
    timer_.start(2000);
    applyTexts();
    reload();
}

void ChatWindow::applyTexts() {
    setWindowTitle(name_);
    input_->setPlaceholderText(strings_.get(QStringLiteral("simple.chat.hint")));
    send_->setText(strings_.get(QStringLiteral("simple.chat.send")));
    clear_->setText(strings_.get(QStringLiteral("simple.chat.clear")));
    reload();
}

void ChatWindow::send() {
    const QString text = input_->text().trimmed();
    if (text.isEmpty()) return;
    QString answer;
    if (!client_.request({QStringLiteral("chat-send"), address_, escape(text)}, &answer)) return;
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
    box.setText(strings_.get(QStringLiteral("simple.chat.clear")) + QStringLiteral(": ") + name_);
    QPushButton *yes = box.addButton(strings_.get(QStringLiteral("simple.chat.clear")), QMessageBox::AcceptRole);
    box.addButton(strings_.get(QStringLiteral("simple.expert.cancel")), QMessageBox::RejectRole);
    box.exec();
    if (box.clickedButton() != yes) return;
    QString answer;
    client_.request({QStringLiteral("chat-clear"), address_}, &answer);
    reload();
}

void ChatWindow::reload() {
    QString answer;
    if (!client_.request({QStringLiteral("chat-log"), address_, QStringLiteral("0")}, &answer)) return;
    QStringList out;
    int count = 0;
    for (const QString &line : answer.split(QLatin1Char('\n'))) {
        const QStringList f = line.split(QLatin1Char('\t'));
        if (f.size() < 5 || f.at(0) != QLatin1String("msg")) continue;
        const int flags = f.at(2).toInt();
        const bool mine = (flags & 1) != 0;
        const QString mark = !mine ? QString() : (flags & 2) ? QStringLiteral(" \u2713") : QStringLiteral(" \u2026");
        const QString time = QDateTime::fromMSecsSinceEpoch(f.at(3).toLongLong()).toString(QStringLiteral("HH:mm"));
        out << QStringLiteral("%1 %2  %3%4").arg(mine ? QStringLiteral(">") : QStringLiteral("<"), unescape(f.at(4)), time, mark);
        ++count;
    }
    if (count > 0 && isActiveWindow()) {
        QString ignored;
        client_.request({QStringLiteral("chat-read"), address_}, &ignored);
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
