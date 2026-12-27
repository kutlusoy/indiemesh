#include "chatwindow.h"

#include <QClipboard>
#include <QDateTime>
#include <QDragEnterEvent>
#include <QDropEvent>
#include <QFile>
#include <QFileDialog>
#include <QFileInfo>
#include <QImage>
#include <QTextDocument>
#include <QListWidget>
#include <QMimeData>
#include <QUrl>
#include <QGuiApplication>
#include <QHBoxLayout>
#include <QLineEdit>
#include <QMessageBox>
#include <QtMath>
#include <algorithm>
#include <QPlainTextEdit>
#include <QSettings>
#include <QTextEdit>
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
    log_ = new QTextEdit;
    log_->setReadOnly(true);
    input_ = new QLineEdit;
    send_ = new QPushButton;
    clear_ = new QPushButton;
    share_ = new QPushButton;
    share_->setVisible(room_);
    attach_ = new QPushButton(QStringLiteral("+"));
    attach_->setProperty("ghost", true);
    ping_ = new QPushButton(QString::fromUtf8("\xF0\x9F\x94\x94"));
    ping_->setProperty("ghost", true);
    ping_->setVisible(!room_);
    files_ = new QListWidget;
    files_->setMaximumHeight(110);
    files_->setVisible(false);
    tray_ = new QListWidget;
    tray_->setMaximumHeight(72);
    tray_->setVisible(false);
    accept_ = new QPushButton;
    decline_ = new QPushButton;
    save_ = new QPushButton;
    for (QPushButton *b : {accept_, decline_, save_}) b->setProperty("ghost", true);
    setAcceptDrops(true);
    auto *row = new QHBoxLayout;
    row->addWidget(attach_);
    row->addWidget(ping_);
    row->addWidget(input_, 1);
    row->addWidget(send_);
    auto *column = new QVBoxLayout(this);
    column->setContentsMargins(16, 16, 16, 16);
    column->setSpacing(10);
    send_->setProperty("primary", true);
    clear_->setProperty("ghost", true);
    share_->setProperty("ghost", true);
    column->addWidget(log_, 1);
    column->addWidget(files_);
    column->addWidget(tray_);
    auto *fileRow = new QHBoxLayout;
    fileRow->addWidget(accept_);
    fileRow->addWidget(decline_);
    fileRow->addWidget(save_);
    column->addLayout(fileRow);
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
    connect(attach_, &QPushButton::clicked, this, [this] {
        const QString path = QFileDialog::getOpenFileName(this, strings_.get(QStringLiteral("simple.file.attach")));
        if (!path.isEmpty()) stage(path);
    });
    connect(tray_, &QListWidget::itemClicked, this, [this](QListWidgetItem *item) {
        delete tray_->takeItem(tray_->row(item));
        tray_->setVisible(tray_->count() > 0);
    });
    connect(ping_, &QPushButton::clicked, this, [this] {
        QString answer;
        if (!client_.request({QStringLiteral("chat-ping"), address_}, &answer)) return;
        const Note note = ControlClient::parseNote(answer);
        if (!note.ok) QMessageBox::warning(this, QStringLiteral("IndieMesh"), strings_.format(note.key, note.args));
        reload();
    });
    connect(accept_, &QPushButton::clicked, this, [this] { fileAction(QStringLiteral("file-accept")); });
    connect(decline_, &QPushButton::clicked, this, [this] { fileAction(QStringLiteral("file-refuse")); });
    connect(save_, &QPushButton::clicked, this, [this] { fileAction(QStringLiteral("file-save")); });
    connect(files_, &QListWidget::currentRowChanged, this, [this] { reloadFiles(); });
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
    ping_->setToolTip(strings_.get(QStringLiteral("simple.chat.ping")));
    attach_->setToolTip(strings_.get(QStringLiteral("simple.file.attach")));
    accept_->setText(strings_.get(QStringLiteral("simple.file.accept")));
    decline_->setText(strings_.get(QStringLiteral("simple.file.decline")));
    save_->setText(strings_.get(QStringLiteral("simple.file.save")));
    reload();
}

void ChatWindow::send() {
    const QString text = input_->text().trimmed();
    // Picked files go first, then the text; they wait in the tray until Send.
    while (tray_->count() > 0) {
        QListWidgetItem *item = tray_->takeItem(0);
        sendFile(item->data(Qt::UserRole).toString());
        delete item;
    }
    tray_->setVisible(false);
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

void ChatWindow::stage(const QString &path) {
    auto *item = new QListWidgetItem(QFileInfo(path).fileName() + QStringLiteral("   \u2715"));
    item->setData(Qt::UserRole, path);
    tray_->addItem(item);
    tray_->setVisible(true);
}

void ChatWindow::sendFile(const QString &path) {
    QString answer;
    if (!client_.request({room_ ? QStringLiteral("room-file-send") : QStringLiteral("file-send"), address_, path}, &answer)) return;
    const Note note = ControlClient::parseNote(answer);
    if (!note.ok) QMessageBox::warning(this, QStringLiteral("IndieMesh"), strings_.format(note.key, note.args));
    reload();
}

void ChatWindow::dragEnterEvent(QDragEnterEvent *event) {
    if (event->mimeData()->hasUrls()) event->acceptProposedAction();
}

void ChatWindow::dropEvent(QDropEvent *event) {
    for (const QUrl &url : event->mimeData()->urls()) {
        if (url.isLocalFile()) stage(url.toLocalFile());
    }
}

// The item list holds one line per file; the id and state ride along as data.
void ChatWindow::reloadFiles() {
    QString answer;
    if (!client_.request({room_ ? QStringLiteral("room-files") : QStringLiteral("files"), address_}, &answer)) return;
    const QString keep = files_->currentItem() ? files_->currentItem()->data(Qt::UserRole).toString() : QString();
    QStringList texts, ids, states;
    fileLog_.clear();
    for (const QString &line : answer.split(QLatin1Char('\n'))) {
        const QStringList f = line.split(QLatin1Char('\t'));
        if (f.size() < 7 || f.at(0) != QLatin1String("file")) continue;
        const bool mine = f.at(2) == QLatin1String("1");
        const double size = f.at(3).toDouble();
        const QString sizeText = size >= 1048576 ? QStringLiteral("%1 MB").arg(size / 1048576.0, 0, 'f', 1) : QStringLiteral("%1 KB").arg(qMax(1, int(qCeil(size / 1024.0))));
        QString state = f.at(5);
        QString label = strings_.get(QStringLiteral("simple.file.") + (state == QLatin1String("offered") && mine ? QStringLiteral("waiting") : state));
        if (state == QLatin1String("active") && size > 0) label += QStringLiteral(" %1%").arg(int(f.at(4).toDouble() * 100 / size));
        if (room_ && mine && f.size() >= 11) label += QStringLiteral(" %1/%2").arg(f.at(10), f.at(9));
        const QString who = room_ && !mine && f.size() >= 9 ? unescape(f.at(8)) + QStringLiteral(": ") : QString();
        const QString text = QStringLiteral("%1 %2%3  %4 \u00B7 %5").arg(mine ? QStringLiteral(">") : QStringLiteral("<"), who, unescape(f.at(6)), sizeText, label);
        if (f.size() >= 8) {
            const qint64 ms = f.at(7).toLongLong();
            const QString picture = thumbnail(f.at(1), unescape(f.at(6)), state);
            fileLog_ << qMakePair(ms, text.toHtmlEscaped() + QStringLiteral("  ") + QDateTime::fromMSecsSinceEpoch(ms).toString(QStringLiteral("HH:mm"))
                                          + (picture.isEmpty() ? QString() : QStringLiteral("<br><img src=\"%1\">").arg(picture)));
        }
        // The list below the log only holds what can be answered or saved.
        if (mine || state == QLatin1String("failed") || state == QLatin1String("refused")) continue;
        texts << text;
        ids << f.at(1);
        states << QStringLiteral("in-") + state;
    }
    files_->blockSignals(true);
    files_->clear();
    int row = -1;
    for (int i = 0; i < texts.size(); ++i) {
        auto *item = new QListWidgetItem(texts.at(i), files_);
        item->setData(Qt::UserRole, ids.at(i));
        item->setData(Qt::UserRole + 1, states.at(i));
        if (ids.at(i) == keep) row = i;
    }
    if (row >= 0) files_->setCurrentRow(row);
    files_->blockSignals(false);
    files_->setVisible(!texts.isEmpty());
    const QString state = files_->currentItem() ? files_->currentItem()->data(Qt::UserRole + 1).toString() : QString();
    accept_->setVisible(!texts.isEmpty());
    decline_->setVisible(!texts.isEmpty());
    save_->setVisible(!texts.isEmpty());
    accept_->setEnabled(state == QLatin1String("in-offered"));
    decline_->setEnabled(state == QLatin1String("in-offered") || state == QLatin1String("in-active"));
    save_->setEnabled(state == QLatin1String("in-done"));
}

// A received picture shows as a small preview in the log: the name of an image resource of the
// document, made once per file from the stored copy.
QString ChatWindow::thumbnail(const QString &id, const QString &name, const QString &state) {
    static const QStringList kinds{QStringLiteral("png"), QStringLiteral("jpg"), QStringLiteral("jpeg"), QStringLiteral("gif"), QStringLiteral("bmp"), QStringLiteral("webp")};
    if (state != QLatin1String("done") || !kinds.contains(QFileInfo(name).suffix().toLower())) return QString();
    const QString key = QStringLiteral("thumb:") + id;
    if (thumbs_.contains(id)) return thumbs_.value(id);
    QString answer;
    QString shown;
    if (client_.request({QStringLiteral("file-path"), id}, &answer)) {
        const int at = answer.indexOf(QStringLiteral("path="));
        QImage image(at >= 0 ? answer.mid(at + 5).trimmed() : QString());
        if (!image.isNull()) {
            images_.insert(key, image.scaledToWidth(qMin(image.width(), 220), Qt::SmoothTransformation));
            shown = key;
        }
    }
    thumbs_.insert(id, shown);
    return shown;
}

void ChatWindow::fileAction(const QString &command) {
    QListWidgetItem *item = files_->currentItem();
    if (!item) return;
    const QString id = item->data(Qt::UserRole).toString();
    QStringList request{command, id};
    if (command == QLatin1String("file-save")) {
        const QString path = QFileDialog::getSaveFileName(this, strings_.get(QStringLiteral("simple.file.save")));
        if (path.isEmpty()) return;
        QFile::remove(path);
        request << path;
    }
    QString answer;
    if (!client_.request(request, &answer)) return;
    const Note note = ControlClient::parseNote(answer);
    if (!note.ok) QMessageBox::warning(this, QStringLiteral("IndieMesh"), strings_.format(note.key, note.args));
    reload();
}

void ChatWindow::reload() {
    reloadFiles();
    QString answer;
    if (!client_.request({room_ ? QStringLiteral("room-log") : QStringLiteral("chat-log"), address_, QStringLiteral("0")}, &answer)) return;
    if (room_) {
        // The head of a room: how many people were heard lately.
        QString rooms;
        if (client_.request({QStringLiteral("rooms")}, &rooms)) {
            for (const QString &line : rooms.split(QLatin1Char('\n'))) {
                const QStringList r = line.split(QLatin1Char('\t'));
                if (r.size() >= 6 && r.at(0) == QLatin1String("room") && r.at(1) == address_) {
                    setWindowTitle(name_ + QStringLiteral("  \u00B7  ") + strings_.format(QStringLiteral("simple.room.members"), {{QStringLiteral("count"), r.at(4)}}));
                }
            }
        }
    }
    QStringList out;
    int count = 0;
    std::sort(fileLog_.begin(), fileLog_.end(), [](const auto &a, const auto &b) { return a.first < b.first; });
    int nextFile = 0;
    for (const QString &line : answer.split(QLatin1Char('\n'))) {
        const QStringList f = line.split(QLatin1Char('\t'));
        if (f.size() < (room_ ? 6 : 5) || f.at(0) != QLatin1String("msg")) continue;
        while (nextFile < fileLog_.size() && fileLog_.at(nextFile).first <= f.at(3).toLongLong()) {
            out << QStringLiteral("<p>%1</p>").arg(fileLog_.at(nextFile++).second);
            ++count;
        }
        const int flags = f.at(2).toInt();
        const bool mine = (flags & 1) != 0;
        const QString body = (flags & 4) ? QString::fromUtf8("\xF0\x9F\x94\x94 ") + strings_.get(QStringLiteral("simple.chat.ping")) : unescape(f.at(room_ ? 5 : 4));
        const QString mark = !mine || room_ ? QString() : (flags & 2) ? QStringLiteral(" \u2713") : QStringLiteral(" \u2026");
        const QString time = QDateTime::fromMSecsSinceEpoch(f.at(3).toLongLong()).toString(QStringLiteral("HH:mm"));
        // Every author of a room has a colour of their own, like a chat on a channel.
        const bool lines = QSettings(QStringLiteral("IndieMesh"), QStringLiteral("IndieMesh")).value(QStringLiteral("chatstyle")).toString() == QLatin1String("lines");
        const bool night = qApp->property("night").toBool();
        const QString muted = night ? QStringLiteral("#9b9fa7") : QStringLiteral("#646870");
        QString who;
        if ((room_ && !mine) || lines) {
            const QString name = mine ? strings_.get(QStringLiteral("simple.chat.you")) : room_ ? f.at(4) : name_;
            uint h = 0;
            for (QChar ch : name) h = h * 31 + ch.unicode();
            const QColor c = mine ? QColor(muted) : QColor::fromHsv(static_cast<int>(h % 360), 160, night ? 240 : 150);
            who = QStringLiteral("<b style=\"color:%1\">%2</b><br>").arg(c.name(), name.toHtmlEscaped());
        }
        if (lines) {
            out << QStringLiteral("<p style=\"margin:6px 0\">%1%2 <small style=\"color:%3\">%4%5</small></p>")
                       .arg(who, body.toHtmlEscaped().replace(QLatin1Char('\n'), QStringLiteral("<br>")), muted, time, mark);
            ++count;
            continue;
        }
        out << QStringLiteral("<p align=\"%1\" style=\"margin:6px %2px 6px %3px\">%4%5 <small style=\"color:%6\">%7%8</small></p>")
                   .arg(mine ? QStringLiteral("right") : QStringLiteral("left"), mine ? QStringLiteral("0") : QStringLiteral("40"),
                        mine ? QStringLiteral("40") : QStringLiteral("0"), who, body.toHtmlEscaped().replace(QLatin1Char('\n'), QStringLiteral("<br>")), muted, time, mark);
        ++count;
    }
    while (nextFile < fileLog_.size()) {
        out << QStringLiteral("<p>%1</p>").arg(fileLog_.at(nextFile++).second);
        ++count;
    }
    if (count > 0 && isActiveWindow()) {
        QString ignored;
        client_.request({room_ ? QStringLiteral("room-read") : QStringLiteral("chat-read"), address_}, &ignored);
    }
    if (count == 0) out << QStringLiteral("<p>%1</p>").arg(strings_.get(QStringLiteral("simple.chat.empty")).toHtmlEscaped());
    const QString text = out.join(QString());
    if (text == shownHtml_) return;
    shownHtml_ = text;
    log_->setHtml(text);
    // Setting the text drops the image resources of the document: put them back.
    for (auto it = images_.cbegin(); it != images_.cend(); ++it) log_->document()->addResource(QTextDocument::ImageResource, QUrl(it.key()), it.value());
    if (count != shown_) {
        shown_ = count;
        log_->verticalScrollBar()->setValue(log_->verticalScrollBar()->maximum());
    }
}
