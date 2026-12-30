#include "mainwindow.h"
#include "chatwindow.h"

#include "background.h"

#include <QAction>
#include <QApplication>
#include <QCloseEvent>
#include <QCheckBox>
#include <QComboBox>
#include <QSettings>
#include <algorithm>
#include <QClipboard>
#include <functional>
#include <QCoreApplication>
#include <QDialog>
#include <QDir>
#include <QFile>
#include <QFileDialog>
#include <QFileInfo>
#include <QLabel>
#include <QImage>
#include <QLineEdit>
#include <QListWidget>
#include <QInputDialog>
#include <QMessageBox>
#include <QPixmap>
#include <QPlainTextEdit>
#include <QPushButton>
#include <QRegularExpression>
#include <QNetworkAccessManager>
#include <QNetworkReply>
#include <QNetworkRequest>
#include <QUrl>
#include <QDateTime>
#include <QMenu>
#include <QGuiApplication>
#include <QScreen>
#include <QStyleHints>
#include <QShortcut>
#include <QScrollArea>
#include <QStackedWidget>
#include <QSystemTrayIcon>
#include <QThread>
#include "switchbutton.h"
#include <QHBoxLayout>
#include <QPainter>
#include <QFrame>
#include <QGridLayout>
#include <QVBoxLayout>

namespace {
QLabel *label(bool title = false) {
    auto *l = new QLabel;
    l->setWordWrap(true);
    if (title) {
        QFont f = l->font();
        f.setPointSizeF(f.pointSizeF() * 1.5);
        f.setBold(true);
        l->setFont(f);
    }
    return l;
}

// A label that does something when it is pressed.
class ClickLabel : public QLabel {
public:
    std::function<void()> onClick;

protected:
    void mousePressEvent(QMouseEvent *event) override {
        QLabel::mousePressEvent(event);
        if (onClick) onClick();
    }
};

// A small bold heading above a control that has none of its own.
QLabel *caption() {
    auto *l = new QLabel;
    QFont f = l->font();
    f.setBold(true);
    f.setPointSizeF(f.pointSizeF() * 0.9);
    l->setFont(f);
    l->setEnabled(false);
    return l;
}

// Every field has a small heading, so a value in it is never a riddle.
void addItem(QVBoxLayout *layout, QWidget *item) {
    if (qobject_cast<QLineEdit *>(item)) {
        auto *caption = new QLabel;
        QFont f = caption->font();
        f.setBold(true);
        f.setPointSizeF(f.pointSizeF() * 0.9);
        caption->setFont(f);
        caption->setEnabled(false);
        item->setProperty("caption", QVariant::fromValue(caption));
        layout->addWidget(caption);
    }
    layout->addWidget(item);
}

// A rounded card that groups what belongs together.
QFrame *tile(std::initializer_list<QWidget *> items) {
    auto *frame = new QFrame;
    frame->setProperty("tile", true);
    auto *layout = new QVBoxLayout(frame);
    layout->setContentsMargins(16, 12, 16, 14);
    layout->setSpacing(8);
    for (QWidget *item : items) addItem(layout, item);
    return frame;
}

// The content in the middle of a wide window, no wider than a page of text is comfortable.
QWidget *centered(QWidget *inner, int maxWidth) {
    inner->setMaximumWidth(maxWidth);
    auto *outer = new QWidget;
    auto *layout = new QHBoxLayout(outer);
    layout->setContentsMargins(0, 0, 0, 0);
    layout->addStretch(1);
    layout->addWidget(inner, 100);
    layout->addStretch(1);
    return outer;
}

QWidget *column(std::initializer_list<QWidget *> items) {
    auto *w = new QWidget;
    auto *layout = new QVBoxLayout(w);
    layout->setContentsMargins(24, 24, 24, 24);
    layout->setSpacing(12);
    for (QWidget *item : items) addItem(layout, item);
    layout->addStretch();
    // A page taller than the window scrolls; nothing is out of reach.
    auto *scroll = new QScrollArea;
    scroll->setWidgetResizable(true);
    scroll->setFrameShape(QFrame::NoFrame);
    scroll->setHorizontalScrollBarPolicy(Qt::ScrollBarAlwaysOff);
    scroll->viewport()->setAutoFillBackground(false);
    scroll->setWidget(centered(w, 640));
    scroll->widget()->setAutoFillBackground(false);
    return scroll;
}

bool dark(const QWidget *w) { return w->palette().window().color().lightness() < 128; }

QString themeChoice() {
    return QSettings(QStringLiteral("IndieMesh"), QStringLiteral("IndieMesh")).value(QStringLiteral("theme")).toString();
}

// One accent, rounded flat controls, light or dark like the system.
QString sheet(bool night) {
    // The colours of the logo: graphite and white.
    const QString bg = night ? "#131416" : "#f4f4f5", card = night ? "#1e2024" : "#ffffff",
                  text = night ? "#f1f1f2" : "#1a1a1c", muted = night ? "#9b9fa7" : "#646870",
                  line = night ? "#34373d" : "#e0e0e3", accent = night ? "#f1f1f2" : "#444444",
                  onAccent = night ? "#1b1c1f" : "#ffffff";
    return QStringLiteral(
        "QMainWindow, QDialog, QStackedWidget, QWidget#page { background: %1; }"
        "QScrollArea, QScrollArea > QWidget > QWidget { background: transparent; }"
        "QScrollBar:vertical { background: transparent; width: 12px; margin: 2px; }"
        "QScrollBar::handle:vertical { background: %5; border-radius: 4px; min-height: 40px; }"
        "QScrollBar::handle:vertical:hover { background: %4; }"
        "QScrollBar::add-line:vertical, QScrollBar::sub-line:vertical { height: 0; }"
        "QScrollBar::add-page:vertical, QScrollBar::sub-page:vertical { background: transparent; }"
        "QWidget { color: %3; font-size: 14px; }"
        "QLabel[muted=true] { color: %4; }"
        "QLabel[pill=true] { background: %2; border: 1px solid %5; border-radius: 14px; padding: 6px 14px; }"
        "QPushButton { background: %2; border: 1px solid %5; border-radius: 10px; padding: 9px 14px; }"
        "QPushButton:hover { border-color: %6; }"
        "QPushButton[primary=true] { background: %6; border-color: %6; color: %7; font-weight: 600; }"
        "QPushButton[nav=true] { background: transparent; border: none; border-radius: 10px; padding: 10px 14px; text-align: left; color: %4; }"
        "QPushButton[nav=true]:hover { background: %5; }"
        "QPushButton[nav=true]:checked { color: %6; font-weight: 600; background: %5; }"
        "QLineEdit, QPlainTextEdit, QTextEdit { background: %2; border: 1px solid %5; border-radius: 10px; padding: 8px; }"
        "QComboBox { background: %2; border: 1px solid %5; border-radius: 10px; padding: 8px; }"
        "QComboBox::drop-down { border: none; width: 24px; }"
        "QComboBox QAbstractItemView { background: %2; color: %3; border: 1px solid %5; selection-background-color: %5; selection-color: %3; outline: 0; }"
        "QListWidget { background: %2; border: 1px solid %5; border-radius: 12px; padding: 4px; outline: 0; }"
        "QListWidget::item { padding: 8px; border-radius: 8px; }"
        "QListWidget::item:selected, QListWidget::item:hover { background: %5; color: %3; }"
        "QPushButton[ghost=true] { background: transparent; border: none; color: %4; }"
        "QPushButton[ghost=true]:hover { color: %6; }"
        "QFrame[tile=true] { background: %2; border: 1px solid %5; border-radius: 14px; }"
        "QFrame[tile=true] QLabel, QFrame[tile=true] QWidget#plain { background: transparent; border: none; }"
        "QFrame[bar=true] { background: %2; border-right: 1px solid %5; }")
        .arg(bg, card, text, muted, line, accent, onAccent);
}

QIcon avatar(const QString &name, bool online = false) {
    QPixmap px(80, 80);
    px.fill(Qt::transparent);
    QPainter p(&px);
    p.setRenderHint(QPainter::Antialiasing);
    uint h = 0;
    for (QChar ch : name) h = h * 31 + ch.unicode();
    p.setBrush(QColor::fromHsv(static_cast<int>(h % 360), 120, 200));
    p.setPen(Qt::NoPen);
    p.drawEllipse(0, 0, 80, 80);
    p.setPen(Qt::white);
    QFont f;
    f.setPixelSize(36);
    f.setBold(true);
    p.setFont(f);
    p.drawText(px.rect(), Qt::AlignCenter, name.left(1).toUpper());
    if (online) {
        p.setBrush(QColor("#2eb872"));
        p.setPen(QPen(Qt::white, 4));
        p.drawEllipse(QRect(52, 52, 26, 26));
    }
    return QIcon(px);
}
}  // namespace

namespace {
QString svcEscape(const QString &text) {
    QString out;
    for (const QChar c : text) {
        if (c == QLatin1Char('\\')) out += QStringLiteral("\\\\");
        else if (c == QLatin1Char('\t')) out += QStringLiteral("\\t");
        else if (c != QLatin1Char('\n') && c != QLatin1Char('\r')) out += c;
    }
    return out;
}

QString svcUnescape(const QString &text) {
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

MainWindow::MainWindow(const QString &dataDir, const QString &lang)
    : client_(dataDir), strings_(lang) {
    setWindowTitle(QStringLiteral("IndieMesh"));
    setMinimumSize(640, 480);
    // First start: 4:3 landscape, three quarters of the screen height and never wider than the
    // screen allows; after that the window comes back as the user left it.
    {
        QSettings settings(QStringLiteral("IndieMesh"), QStringLiteral("IndieMesh"));
        const QByteArray saved = settings.value(QStringLiteral("window")).toByteArray();
        if (saved.isEmpty() || !restoreGeometry(saved)) {
            const QRect area = QGuiApplication::primaryScreen() ? QGuiApplication::primaryScreen()->availableGeometry() : QRect(0, 0, 1280, 800);
            int h = std::max(480, area.height() * 3 / 4);
            int w = h * 4 / 3;
            if (w > area.width() * 9 / 10) {
                w = area.width() * 9 / 10;
                h = std::min(h, std::max(480, w * 3 / 4));
            }
            resize(std::max(640, w), h);
        }
    }
    applyTheme();
#if QT_VERSION >= QT_VERSION_CHECK(6, 5, 0)
    // With the choice "like the system" the look follows the system while the program runs.
    connect(QGuiApplication::styleHints(), &QStyleHints::colorSchemeChanged, this, [this] { applyTheme(); });
#endif
    stack_ = new QStackedWidget;
    setCentralWidget(stack_);
    stack_->addWidget(buildWelcome());
    stack_->addWidget(buildHome());
    stack_->addWidget(buildAdd());
    stack_->addWidget(buildContact());
    stack_->addWidget(buildBackup());
    stack_->addWidget(buildRestore());
    stack_->addWidget(buildSettings());
    stack_->addWidget(buildRooms());
    stack_->addWidget(buildOffers());
    stack_->addWidget(buildLinks());
    for (QLabel *l : {relayHint_, offersIntro_, internetHint_, programsHint_, offersNote_, backgroundHint_, expertHint_, nickHint_, versionLabel_, backupFileHint_, svcHint_, dynHint_, pubHint_, updHint_, ownHint_, nickLabel_, languageLabel_, themeLabel_, styleLabel_})
        l->setProperty("muted", true);
    // One main action per page, back and later are quiet.
    for (QPushButton *b : {start_, addConfirm_, restoreConfirm_, backupDone_, nickSave_, roomCreate_, roomJoin_, contactChat_, limitsSave_})
        b->setProperty("primary", true);
    for (QPushButton *b : {addBack_, restoreBack_, contactBack_, settingsBack_, roomsBack_, offersBack_, backupLater_})
        b->setProperty("ghost", true);
    // The way back sits at the top left of its page, where it is expected.
    for (QPushButton *b : {addBack_, restoreBack_, contactBack_, settingsBack_, roomsBack_, offersBack_, linksBack_}) {
        QFont f = b->font();
        f.setBold(true);
        b->setFont(f);
        b->setCursor(Qt::PointingHandCursor);
        if (auto *l = qobject_cast<QVBoxLayout *>(b->parentWidget()->layout())) l->setAlignment(b, Qt::AlignLeft);
    }
    for (QLabel *l : {nearbyTitle_, populationTitle_, contactAddress_, contactState_, roomInfo_, restoreError_, addError_})
        l->setProperty("muted", true);
    background_->setChecked(background::autostart());
    setupTray();
    applyTexts();
    connect(&timer_, &QTimer::timeout, this, &MainWindow::refresh);
    timer_.start(1000);
}

MainWindow::~MainWindow() {
    // Only a node that this window started goes away with it.
    if (ownNode_ && node_.state() != QProcess::NotRunning) {
        client_.quit();
        if (!node_.waitForFinished(3000)) node_.kill();
    }
}

QString MainWindow::nodeProgram() const {
    const QString name = QStringLiteral("indiemesh") +
#ifdef Q_OS_WIN
                         QStringLiteral(".exe");
#else
                         QString();
#endif
    const QString beside = QDir(QCoreApplication::applicationDirPath()).filePath(name);
    return QFileInfo::exists(beside) ? beside : name;
}

bool MainWindow::ensureNode() {
    if (client_.running()) return true;
    node_.setProgram(nodeProgram());
    node_.setArguments({QStringLiteral("--data-dir"), client_.dataDir(), QStringLiteral("run")});
    node_.setProcessChannelMode(QProcess::ForwardedChannels);
    node_.start();
    ownNode_ = true;
    for (int i = 0; i < 100; ++i) {
        if (client_.running()) return true;
        if (node_.state() == QProcess::NotRunning) break;
        QCoreApplication::processEvents(QEventLoop::AllEvents, 50);
        QThread::msleep(50);
    }
    return false;
}

QWidget *MainWindow::buildWelcome() {
    welcomeTitle_ = label(true);
    welcomeBody_ = label();
    start_ = new QPushButton;
    restoreLink_ = new QPushButton;
    connect(start_, &QPushButton::clicked, this, [this] { showPage(HomePage); });
    connect(restoreLink_, &QPushButton::clicked, this, [this] { restoreError_->clear(); showPage(RestorePage); });
    return column({welcomeTitle_, welcomeBody_, start_, restoreLink_});
}

QWidget *MainWindow::buildHome() {
    status_ = label(true);
    addressLabel_ = label();
    addressValue_ = label();
    myName_ = label();
    nobody_ = label();
    addressValue_->setTextInteractionFlags(Qt::TextSelectableByMouse);
    qr_ = new QLabel;
    qr_->setAlignment(Qt::AlignCenter);
    copy_ = new QPushButton;
    pair_ = new QPushButton;
    pairHint_ = label();
    pairHint_->setVisible(false);
    connect(pair_, &QPushButton::clicked, this, [this] {
        pairing_ = !pairing_;
        showCode();
    });
    backupBanner_ = label();
    backupNow_ = new QPushButton;
    contactsTitle_ = label();
    list_ = new QListWidget;
    search_ = new QLineEdit;
    connect(search_, &QLineEdit::textChanged, this, [this] { fillContacts(); });
    convs_ = new QListWidget;
    add_ = new QPushButton;
    settings_ = new QPushButton;
    linksButton_ = new QPushButton;
    connect(linksButton_, &QPushButton::clicked, this, [this] {
        refreshLinks();
        showPage(LinksPage);
    });
    roomsButton_ = new QPushButton;
    connect(roomsButton_, &QPushButton::clicked, this, [this] {
        refreshRooms();
        showPage(RoomsPage);
    });
    connect(copy_, &QPushButton::clicked, this, [this] { QApplication::clipboard()->setText(last_.address); });
    connect(add_, &QPushButton::clicked, this, [this] {
        addAddress_->clear();
        addName_->clear();
        addMessage_->clear();
        addError_->clear();
        nearbyList_->clear();
        for (const QString &entry : client_.nearby()) {
            auto *item = new QListWidgetItem(entry.section(QLatin1Char('\t'), 1));
            item->setData(Qt::UserRole, entry.section(QLatin1Char('\t'), 0, 0));
            item->setData(Qt::UserRole + 1, entry.section(QLatin1Char('\t'), 1).section(QLatin1Char('@'), 0, 0));
            nearbyList_->addItem(item);
        }
        if (nearbyList_->count() == 0) {
            auto *item = new QListWidgetItem(strings_.get(QStringLiteral("simple.add.nobody")));
            item->setFlags(Qt::NoItemFlags);
            nearbyList_->addItem(item);
        }
        showPage(AddPage);
    });
    connect(settings_, &QPushButton::clicked, this, [this] {
        nickEdit_->setText(last_.nick);
        showPage(SettingsPage);
    });
    connect(backupNow_, &QPushButton::clicked, this, [this] {
        backupCode_->setPlainText(client_.recoveryCode());
        showPage(BackupPage);
    });
    connect(list_, &QListWidget::currentRowChanged, this, [this](int row) {
        if (row >= 0 && row < rows_.size() && rows_.at(row) >= 0) openContact(rows_.at(row));
    });
    new QShortcut(QKeySequence::New, this, [this] { if (stack_->currentIndex() == HomePage) add_->click(); });
    new QShortcut(QKeySequence::Preferences, this, [this] { if (stack_->currentIndex() == HomePage) settings_->click(); });
    new QShortcut(QKeySequence(Qt::Key_Escape), this, [this] {
        if (stack_->currentIndex() != HomePage && stack_->currentIndex() != Welcome) showPage(HomePage);
    });
    status_->setProperty("pill", true);
    for (QLabel *l : {addressLabel_, myName_, contactsTitle_, pairHint_}) l->setProperty("muted", true);
    add_->setProperty("primary", true);
    pair_->setProperty("primary", true);
    convs_->setIconSize(QSize(40, 40));
    convs_->setSpacing(2);
    connect(convs_, &QListWidget::itemClicked, this, [this](QListWidgetItem *item) {
        const QString address = item->data(Qt::UserRole).toString();
        if (address.isEmpty()) return;
        if (item->data(Qt::UserRole + 2).toBool()) openRoom(address, item->data(Qt::UserRole + 1).toString());
        else openChat(address, item->data(Qt::UserRole + 1).toString());
    });
    // A right click offers to delete the conversation or to leave the room.
    convs_->setContextMenuPolicy(Qt::CustomContextMenu);
    connect(convs_, &QListWidget::customContextMenuRequested, this, [this](const QPoint &pos) {
        QListWidgetItem *item = convs_->itemAt(pos);
        if (!item || item->data(Qt::UserRole).toString().isEmpty()) return;
        const bool room = item->data(Qt::UserRole + 2).toBool();
        const QString address = item->data(Qt::UserRole).toString();
        QMenu menu;
        QAction *drop = menu.addAction(strings_.get(room ? QStringLiteral("simple.room.leave") : QStringLiteral("simple.chat.clear")));
        if (menu.exec(convs_->viewport()->mapToGlobal(pos)) != drop) return;
        QString ignored;
        client_.request({room ? QStringLiteral("room-leave") : QStringLiteral("chat-clear"), address}, &ignored);
        refresh();
    });
    list_->setIconSize(QSize(40, 40));
    list_->setSpacing(2);
    auto *chats = new QWidget;
    auto *cl = new QVBoxLayout(chats);
    cl->setContentsMargins(20, 20, 20, 12);
    cl->setSpacing(12);
    status_->setAlignment(Qt::AlignCenter);
    cl->addWidget(status_);
    cl->addWidget(backupBanner_);
    cl->addWidget(backupNow_);
    cl->addWidget(convs_, 1);
    auto *people = new QWidget;
    auto *pl2 = new QVBoxLayout(people);
    pl2->setContentsMargins(20, 20, 20, 12);
    pl2->setSpacing(12);
    pl2->addWidget(search_);
    requestsBox_ = new QWidget;
    requestsBox_->setObjectName(QStringLiteral("plain"));
    auto *rbl = new QVBoxLayout(requestsBox_);
    rbl->setContentsMargins(0, 0, 0, 0);
    rbl->setSpacing(8);
    pl2->addWidget(requestsBox_);
    pl2->addWidget(list_, 1);
    auto *actions = new QHBoxLayout;
    actions->addWidget(add_, 2);
    actions->addWidget(roomsButton_, 1);
    pl2->addLayout(actions);
    auto *me = new QWidget;
    auto *mine = new QHBoxLayout(me);
    mine->setContentsMargins(20, 20, 20, 12);
    mine->setSpacing(16);
    auto *meLeft = new QVBoxLayout;
    auto *ml = new QVBoxLayout;
    ml->setSpacing(10);
    meLeft->setSpacing(10);
    mine->addLayout(meLeft, 1);
    mine->addLayout(ml, 1);
    qr_->setAlignment(Qt::AlignCenter);
    addressValue_->setAlignment(Qt::AlignCenter);
    myName_->setAlignment(Qt::AlignCenter);
    addressLabel_->setAlignment(Qt::AlignCenter);
    auto *stats = new QGridLayout;
    stats->setSpacing(10);
    for (int i = 0; i < 4; ++i) {
        statNames_[i] = label();
        statNames_[i]->setProperty("muted", true);
        statValues_[i] = label(true);
        statValues_[i]->setText(QStringLiteral("0"));
        stats->addWidget(tile({statNames_[i], statValues_[i]}), i / 2, i % 2);
    }
    ml->addLayout(stats);
    ml->addStretch();
    ml->addWidget(linksButton_);
    ml->addWidget(settings_);
    auto *shareRow = new QWidget;
    shareRow->setObjectName(QStringLiteral("plain"));
    auto *share = new QHBoxLayout(shareRow);
    share->setContentsMargins(0, 0, 0, 0);
    share->addWidget(copy_);
    share->addWidget(pair_);
    meLeft->addWidget(tile({qr_, pairHint_, addressLabel_, addressValue_, myName_, shareRow}));
    meLeft->addStretch();
    tabs_ = new QStackedWidget;
    tabs_->addWidget(centered(chats, 820));
    tabs_->addWidget(centered(people, 820));
    tabs_->addWidget(centered(me, 900));
    navChats_ = new QPushButton;
    navPeople_ = new QPushButton;
    navMe_ = new QPushButton;
    auto *bar = new QFrame;
    bar->setProperty("bar", true);
    auto *bl = new QVBoxLayout(bar);
    bl->setContentsMargins(12, 16, 12, 16);
    bl->setSpacing(4);
    bar->setFixedWidth(190);
    for (QPushButton *b : {navChats_, navPeople_, navMe_}) {
        b->setProperty("nav", true);
        b->setCheckable(true);
        b->setCursor(Qt::PointingHandCursor);
        bl->addWidget(b);
    }
    bl->addStretch();
    connect(navChats_, &QPushButton::clicked, this, [this] { selectTab(0); });
    connect(navPeople_, &QPushButton::clicked, this, [this] { selectTab(1); });
    connect(navMe_, &QPushButton::clicked, this, [this] { selectTab(2); });
    auto *page = new QWidget;
    page->setObjectName(QStringLiteral("page"));
    auto *pl = new QHBoxLayout(page);
    pl->setContentsMargins(0, 0, 0, 0);
    pl->setSpacing(0);
    pl->addWidget(bar);
    pl->addWidget(tabs_, 1);
    selectTab(0);
    return page;
}

void MainWindow::openChat(const QString &address, const QString &name) {
    ChatWindow *&window = chats_[address];
    if (!window) window = new ChatWindow(client_, strings_, address, name);
    window->show();
    window->raise();
    window->activateWindow();
}

// The look the owner chose, or the one of the system.
void MainWindow::applyTheme() {
    const QString choice = themeChoice();
    const bool night = choice == QLatin1String("dark") || (choice != QLatin1String("light") && dark(this));
    qApp->setProperty("night", night);
    qApp->setStyleSheet(sheet(night));
}

void MainWindow::openRoom(const QString &id, const QString &name) {
    ChatWindow *&window = roomWindows_[id];
    if (!window) window = new ChatWindow(client_, strings_, id, name, true);
    window->show();
    window->raise();
    window->activateWindow();
}

void MainWindow::selectTab(int index) {
    tabs_->setCurrentIndex(index);
    navChats_->setChecked(index == 0);
    navPeople_->setChecked(index == 1);
    navMe_->setChecked(index == 2);
}

QWidget *MainWindow::buildAdd() {
    addAddress_ = new QLineEdit;
    addName_ = new QLineEdit;
    addMessage_ = new QLineEdit;
    addMessage_->setMaxLength(280);
    addError_ = label();
    addIpHint_ = label();
    nearbyTitle_ = label();
    nearbyList_ = new QListWidget;
    nearbyList_->setMaximumHeight(120);
    connect(nearbyList_, &QListWidget::itemClicked, this, [this](QListWidgetItem *item) {
        addAddress_->setText(item->data(Qt::UserRole).toString());
        const QString nick = item->data(Qt::UserRole + 1).toString();
        if (addName_->text().isEmpty() && !nick.contains(QLatin1String(".."))) addName_->setText(nick);
    });
    addConfirm_ = new QPushButton;
    addBack_ = new QPushButton;
    connect(addConfirm_, &QPushButton::clicked, this, [this] {
        const QString address = addAddress_->text().trimmed();
        if (address.isEmpty()) return;
        const QString given = addName_->text().trimmed();
        QString kind;
        bool place = false;
        if (client_.request({QStringLiteral("endpoint"), address}, &kind)) place = kind.contains(QStringLiteral("endpoint\t1"));
        if (place) {
            const Note reached = client_.add(address, QString());
            if (reached.ok) {
                notify(reached);
                showPage(HomePage);
                refresh();
            } else {
                showError(addError_, reached);
            }
            return;
        }
        const QString who = strings_.format(QStringLiteral("simple.add.confirm"), {{QStringLiteral("name"), given.isEmpty() ? address : given}, {QStringLiteral("address"), address}});
        if (QMessageBox::question(this, QString(), who) != QMessageBox::Yes) return;
        const QString message = addMessage_->text().trimmed().replace(QLatin1Char('\t'), QLatin1Char(' '));
        QString answer;
        const Note note = message.isEmpty() ? client_.add(address, given)
            : (client_.request({QStringLiteral("request"), address, given, message}, &answer) ? ControlClient::parseNote(answer) : Note{false, QStringLiteral("simple.error.retry"), {}});
        if (note.ok) {
            showPage(HomePage);
            refresh();
        } else {
            showError(addError_, note);
        }
    });
    connect(addBack_, &QPushButton::clicked, this, [this] { showPage(HomePage); });
    addTitle_ = label(true);
    return column({addBack_, addTitle_, tile({nearbyTitle_, nearbyList_}), tile({addAddress_, addName_, addMessage_, addIpHint_}), addError_, addConfirm_});
}

QWidget *MainWindow::buildLinks() {
    linksTitle_ = label(true);
    linksReach_ = label();
    linksReach_->setProperty("muted", true);
    linksList_ = new QListWidget;
    linksList_->setSelectionMode(QAbstractItemView::NoSelection);
    linksBack_ = new QPushButton;
    linksBack_->setProperty("ghost", true);
    connect(linksBack_, &QPushButton::clicked, this, [this] { showPage(HomePage); });
    return column({linksBack_, linksTitle_, linksReach_, linksList_});
}

// The nodes this computer has a session with, what carries each link and who they are.
void MainWindow::refreshLinks() {
    QString answer;
    if (!client_.request({QStringLiteral("network")}, &answer)) return;
    linksList_->clear();
    for (const QString &line : answer.split(QLatin1Char('\n'))) {
        const QStringList f = line.split(QLatin1Char('\t'));
        if (f.size() >= 2 && f[0] == QLatin1String("routes")) {
            linksReach_->setText(strings_.format(QStringLiteral("simple.links.reach"), {{QStringLiteral("count"), f[1]}}));
        }
        if (f.size() < 4 || f[0] != QLatin1String("neighbour")) continue;
        QString how = strings_.get(QStringLiteral("simple.links.") + f[3]);
        if (!f[2].isEmpty()) how += QStringLiteral(" \u00B7 ") + f[2];
        if (f.size() >= 5 && !f[4].isEmpty()) how += QStringLiteral(" \u00B7 v") + f[4];
        if (f.size() >= 8 && f[7] == QLatin1String("1")) how = strings_.get(QStringLiteral("simple.links.board")) + QStringLiteral(" \u00B7 ") + how;
        linksList_->addItem(f[1] + QStringLiteral("\n") + how);
    }
    if (linksList_->count() == 0) {
        auto *item = new QListWidgetItem(strings_.get(QStringLiteral("simple.links.empty")));
        item->setFlags(Qt::NoItemFlags);
        linksList_->addItem(item);
    }
}

QWidget *MainWindow::buildRooms() {
    roomsTitle_ = label(true);
    roomsNewTitle_ = label();
    roomsJoinTitle_ = label();
    roomInfo_ = label();
    roomInfo_->setTextInteractionFlags(Qt::TextSelectableByMouse);
    roomsList_ = new QListWidget;
    roomsList_->setMaximumHeight(140);
    roomName_ = new QLineEdit;
    roomHours_ = new QLineEdit(QStringLiteral("24"));
    roomHoursHint_ = label();
    roomHoursHint_->setProperty("muted", true);
    roomInvite_ = new QLineEdit;
    roomCreate_ = new QPushButton;
    roomJoin_ = new QPushButton;
    roomsBack_ = new QPushButton;
    roomsOpen_ = new QPushButton;
    auto open = [this](const QString &id, const QString &name) {
        ChatWindow *&window = roomWindows_[id];
        if (!window) window = new ChatWindow(client_, strings_, id, name, true);
        window->show();
        window->raise();
        window->activateWindow();
    };
    connect(roomsList_, &QListWidget::itemActivated, this, [open](QListWidgetItem *item) {
        open(item->data(Qt::UserRole).toString(), item->data(Qt::UserRole + 1).toString());
    });
    connect(roomsOpen_, &QPushButton::clicked, this, [this, open] {
        if (QListWidgetItem *item = roomsList_->currentItem())
            open(item->data(Qt::UserRole).toString(), item->data(Qt::UserRole + 1).toString());
    });
    connect(roomCreate_, &QPushButton::clicked, this, [this] {
        QString answer;
        if (!client_.request({QStringLiteral("room-new"), roomName_->text().trimmed(), roomHours_->text().trimmed()}, &answer)) return;
        const Note note = ControlClient::parseNote(answer);
        const int at = answer.indexOf(QStringLiteral("invite="));
        if (note.ok && at >= 0) {
            const QString link = answer.mid(at + 7).trimmed();
            QGuiApplication::clipboard()->setText(link);
            roomInfo_->setText(link);
            roomName_->clear();
        } else {
            showError(roomInfo_, note);
        }
        refreshRooms();
    });
    connect(roomJoin_, &QPushButton::clicked, this, [this] {
        QString answer;
        if (!client_.request({QStringLiteral("room-join"), roomInvite_->text().trimmed()}, &answer)) return;
        const Note note = ControlClient::parseNote(answer);
        if (note.ok) {
            roomInvite_->clear();
            roomInfo_->clear();
        } else {
            showError(roomInfo_, note);
        }
        refreshRooms();
    });
    connect(roomsBack_, &QPushButton::clicked, this, [this] { showPage(HomePage); });
    return column({roomsBack_, roomsTitle_, tile({roomsList_, roomsOpen_}), tile({roomsNewTitle_, roomName_, roomHours_, roomHoursHint_, roomCreate_, roomInfo_}),
                   tile({roomsJoinTitle_, roomInvite_, roomJoin_})});
}

// The provider learns this device's public address from the request itself, so a plain GET is enough.
void MainWindow::updateDynDns() {
    QString answer;
    if (!client_.request({QStringLiteral("dyndns")}, &answer)) return;
    QString address;
    for (const QString &line : answer.split(QLatin1Char('\n'))) {
        const QStringList f = line.split(QLatin1Char('\t'));
        if (f.size() == 2 && f.at(0) == QLatin1String("dyndns")) address = f.at(1);
    }
    if (address.isEmpty()) return;
    QNetworkRequest request{QUrl(address)};
    request.setTransferTimeout(15000);
    request.setRawHeader("User-Agent", "IndieMesh");
    QNetworkReply *reply = dynNet_->get(request);
    connect(reply, &QNetworkReply::finished, this, [this, reply] {
        static const QRegularExpression refused(QStringLiteral("^\\s*(ko|bad|nohost|abuse|911|!yours|notfqdn|dnserr)"), QRegularExpression::CaseInsensitiveOption);
        const int code = reply->attribute(QNetworkRequest::HttpStatusCodeAttribute).toInt();
        const QString body = QString::fromUtf8(reply->read(128));
        dynOk_ = reply->error() == QNetworkReply::NoError && code >= 200 && code < 300 && !refused.match(body).hasMatch();
        dynAt_ = QDateTime::currentMSecsSinceEpoch();
        reply->deleteLater();
        showDynResult();
    });
}

void MainWindow::showDynResult() {
    if (dynAt_ == 0) {
        dynResult_->setText(strings_.get(QStringLiteral("expert.dyndns.none")));
        return;
    }
    dynResult_->setText(strings_.format(dynOk_ ? QStringLiteral("expert.dyndns.ok") : QStringLiteral("expert.dyndns.fail"),
                                        {{QStringLiteral("time"), QDateTime::fromMSecsSinceEpoch(dynAt_).toString(QStringLiteral("yyyy-MM-dd HH:mm"))}}));
}

void MainWindow::refreshRooms() {
    QString answer;
    if (!client_.request({QStringLiteral("rooms")}, &answer)) return;
    const int row = roomsList_->currentRow();
    const QSignalBlocker block(roomsList_);
    roomsList_->clear();
    for (const QString &line : answer.split(QLatin1Char('\n'))) {
        const QStringList f = line.split(QLatin1Char('\t'));
        if (f.size() < 6 || f.at(0) != QLatin1String("room")) continue;
        QString text = f.at(2) + QStringLiteral("  (") +
                       strings_.format(QStringLiteral("simple.room.members"), {{QStringLiteral("count"), f.at(4)}});
        if (f.at(5).toInt() > 0)
            text += QStringLiteral(" \u2022 ") + strings_.format(QStringLiteral("simple.chat.new"), {{QStringLiteral("count"), f.at(5)}});
        text += QLatin1Char(')');
        auto *item = new QListWidgetItem(text);
        item->setData(Qt::UserRole, f.at(1));
        item->setData(Qt::UserRole + 1, f.at(2));
        roomsList_->addItem(item);
    }
    if (roomsList_->count() == 0) {
        auto *item = new QListWidgetItem(strings_.get(QStringLiteral("simple.room.empty")));
        item->setFlags(Qt::NoItemFlags);
        roomsList_->addItem(item);
    } else if (row >= 0 && row < roomsList_->count()) {
        roomsList_->setCurrentRow(row);
    }
}

QWidget *MainWindow::buildContact() {
    contactName_ = label(true);
    contactShort_ = label();
    contactShort_->setProperty("muted", true);
    populationTitle_ = label();
    populationList_ = new QListWidget;
    populationList_->setMaximumHeight(120);
    connect(populationList_, &QListWidget::itemClicked, this, [this](QListWidgetItem *item) {
        if (!(item->flags() & Qt::ItemIsEnabled)) return;
        add_->click();
        addAddress_->setText(item->data(Qt::UserRole).toString());
        const QString nick = item->data(Qt::UserRole + 1).toString();
        if (!nick.contains(QLatin1String(".."))) addName_->setText(nick);
    });
    contactAddress_ = label();
    contactAddress_->setTextInteractionFlags(Qt::TextSelectableByMouse);
    contactState_ = label();
    contactChat_ = new QPushButton;
    contactRename_ = new QPushButton;
    contactFavourite_ = new QPushButton;
    contactMore_ = new QPushButton;
    contactBlock_ = new QPushButton;
    contactRemove_ = new QPushButton;
    contactBack_ = new QPushButton;
    connect(contactBlock_, &QPushButton::clicked, this, [this] {
        if (selected_ < 0 || selected_ >= last_.contacts.size()) return;
        const Contact c = last_.contacts.at(selected_);
        if (!c.blocked) {
            QMessageBox box(this);
            box.setText(strings_.format(QStringLiteral("simple.contact.block.confirm"), {{QStringLiteral("name"), c.name}}));
            QPushButton *yes = box.addButton(strings_.get(QStringLiteral("simple.contact.block")), QMessageBox::AcceptRole);
            box.addButton(strings_.get(QStringLiteral("simple.expert.cancel")), QMessageBox::RejectRole);
            box.exec();
            if (box.clickedButton() != yes) return;
        }
        notify(client_.simple(c.blocked ? QStringLiteral("unblock") : QStringLiteral("block"), c.address));
        showPage(HomePage);
        refresh();
    });
    connect(contactRemove_, &QPushButton::clicked, this, [this] {
        if (selected_ < 0 || selected_ >= last_.contacts.size()) return;
        client_.simple(QStringLiteral("remove"), last_.contacts.at(selected_).address);
        showPage(HomePage);
        refresh();
    });
    connect(contactRename_, &QPushButton::clicked, this, [this] {
        if (selected_ < 0 || selected_ >= last_.contacts.size()) return;
        const Contact c = last_.contacts.at(selected_);
        bool ok = false;
        const QString name = QInputDialog::getText(this, strings_.get(QStringLiteral("simple.contact.rename")), strings_.get(QStringLiteral("simple.add.name")), QLineEdit::Normal, c.name, &ok).trimmed();
        if (!ok || name.isEmpty()) return;
        notify(client_.simple(QStringLiteral("rename"), c.address, name));
        showPage(HomePage);
        refresh();
    });
    connect(contactChat_, &QPushButton::clicked, this, [this] {
        if (selected_ < 0 || selected_ >= last_.contacts.size()) return;
        const Contact c = last_.contacts.at(selected_);
        openChat(c.address, c.name);
    });
    connect(contactBack_, &QPushButton::clicked, this, [this] { showPage(HomePage); });
    connect(contactFavourite_, &QPushButton::clicked, this, [this] {
        if (selected_ < 0 || selected_ >= last_.contacts.size()) return;
        const QString address = last_.contacts.at(selected_).address;
        QSettings settings(QStringLiteral("IndieMesh"), QStringLiteral("IndieMesh"));
        QStringList loved = settings.value(QStringLiteral("favorites")).toStringList();
        if (!loved.removeOne(address)) loved.append(address);
        settings.setValue(QStringLiteral("favorites"), loved);
        openContact(selected_);
    });
    capTitle_ = caption();
    capHint_ = label();
    capHint_->setProperty("muted", true);
    capRelay_ = new SwitchButton;
    capRelayHint_ = label();
    capRelayHint_->setProperty("muted", true);
    capInternet_ = new SwitchButton;
    capInternetHint_ = label();
    capInternetHint_->setProperty("muted", true);
    auto saveCaps = [this] {
        if (selected_ < 0 || selected_ >= last_.contacts.size() || updBusy_) return;
        QString a;
        if (!client_.request({QStringLiteral("trust-set"), last_.contacts.at(selected_).address, capRelay_->isChecked() ? QStringLiteral("1") : QStringLiteral("0"),
                              capInternet_->isChecked() ? QStringLiteral("1") : QStringLiteral("0")}, &a))
            return;
        const Note note = ControlClient::parseNote(a);
        if (!note.ok) notify(note);
    };
    connect(capRelay_, &QAbstractButton::toggled, this, saveCaps);
    connect(capInternet_, &QAbstractButton::toggled, this, saveCaps);
    // Everything under "More" sits in the same tile as the buttons above it.
    contactMorePanel_ = new QWidget;
    auto *moreLayout = new QVBoxLayout(contactMorePanel_);
    moreLayout->setContentsMargins(0, 0, 0, 0);
    moreLayout->setSpacing(8);
    for (QWidget *w : {static_cast<QWidget *>(contactRename_), static_cast<QWidget *>(contactBlock_), static_cast<QWidget *>(capTitle_), static_cast<QWidget *>(capHint_),
                       static_cast<QWidget *>(capRelay_), static_cast<QWidget *>(capRelayHint_), static_cast<QWidget *>(capInternet_), static_cast<QWidget *>(capInternetHint_),
                       static_cast<QWidget *>(contactRemove_)})
        moreLayout->addWidget(w);
    contactMorePanel_->setVisible(false);
    connect(contactMore_, &QPushButton::clicked, this, [this] { contactMorePanel_->setVisible(!contactMorePanel_->isVisible()); });
    populationTile_ = tile({populationTitle_, populationList_});
    return column({contactBack_, tile({contactName_, contactShort_, contactAddress_, contactState_}), populationTile_, tile({contactChat_, contactFavourite_, contactMore_, contactMorePanel_})});
}

QWidget *MainWindow::buildBackup() {
    backupTitle_ = label(true);
    backupBody_ = label();
    backupCode_ = new QPlainTextEdit;
    backupCode_->setReadOnly(true);
    backupCode_->setMaximumHeight(90);
    backupCopy_ = new QPushButton;
    backupDone_ = new QPushButton;
    backupLater_ = new QPushButton;
    backupFileHint_ = label();
    backupPassword_ = new QLineEdit;
    backupPassword_->setEchoMode(QLineEdit::Password);
    backupFile_ = new QPushButton;
    sharesNeeded_ = new QLineEdit(QStringLiteral("2"));
    sharesTotal_ = new QLineEdit(QStringLiteral("3"));
    sharesButton_ = new QPushButton;
    connect(sharesButton_, &QPushButton::clicked, this, [this] {
        QString answer;
        if (!client_.request({QStringLiteral("backup-shares"), sharesNeeded_->text().trimmed(), sharesTotal_->text().trimmed()}, &answer)) return;
        QStringList lines;
        for (const QString &line : answer.split(QLatin1Char('\n'))) {
            const QStringList f = line.split(QLatin1Char('\t'));
            if (f.size() == 3 && f.at(0) == QLatin1String("share"))
                lines << strings_.format(QStringLiteral("simple.backup.share"), {{QStringLiteral("n"), f.at(1)}}) + QStringLiteral(": ") + f.at(2);
        }
        if (lines.isEmpty()) {
            notify(ControlClient::parseNote(answer));
            return;
        }
        QDialog dialog(this);
        auto *box = new QVBoxLayout(&dialog);
        auto *hint = new QLabel(strings_.format(QStringLiteral("simple.backup.friends.hint"),
                                                {{QStringLiteral("needed"), sharesNeeded_->text().trimmed()}, {QStringLiteral("total"), sharesTotal_->text().trimmed()}}));
        hint->setWordWrap(true);
        auto *text = new QPlainTextEdit(lines.join(QStringLiteral("\n\n")));
        text->setReadOnly(true);
        auto *copy = new QPushButton(strings_.get(QStringLiteral("simple.home.copy")));
        auto *close = new QPushButton(strings_.get(QStringLiteral("simple.dialog.back")));
        box->addWidget(hint);
        box->addWidget(text);
        box->addWidget(copy);
        box->addWidget(close);
        connect(copy, &QPushButton::clicked, &dialog, [text] { QApplication::clipboard()->setText(text->toPlainText()); });
        connect(close, &QPushButton::clicked, &dialog, &QDialog::accept);
        dialog.resize(480, 360);
        dialog.exec();
        client_.backupDone();
        refresh();
    });
    connect(backupFile_, &QPushButton::clicked, this, [this] {
        const QString password = backupPassword_->text();
        if (password.isEmpty()) return;
        QString answer;
        if (!client_.request({QStringLiteral("backup-file"), password}, &answer)) return;
        const int at = answer.indexOf(QStringLiteral("file="));
        if (at < 0) {
            notify(ControlClient::parseNote(answer));
            return;
        }
        const QString path = QFileDialog::getSaveFileName(this, strings_.get(QStringLiteral("simple.backup.file")), QStringLiteral("indiemesh-backup.txt"));
        if (path.isEmpty()) return;
        QFile out(path);
        if (!out.open(QIODevice::WriteOnly | QIODevice::Truncate)) {
            notify({false, QStringLiteral("simple.error.retry"), {}});
            return;
        }
        out.write(answer.mid(at + 5).trimmed().toUtf8());
        out.close();
        backupPassword_->clear();
        notify(client_.backupDone());
        refresh();
    });
    connect(backupCopy_, &QPushButton::clicked, this, [this] { QApplication::clipboard()->setText(backupCode_->toPlainText()); });
    connect(backupDone_, &QPushButton::clicked, this, [this] {
        notify(client_.backupDone());
        backupCode_->clear();
        showPage(HomePage);
        refresh();
    });
    connect(backupLater_, &QPushButton::clicked, this, [this] {
        client_.backupLater();
        backupCode_->clear();
        showPage(HomePage);
        refresh();
    });
    return column({backupTitle_, tile({backupBody_, backupCode_, backupCopy_}), tile({backupFileHint_, backupPassword_, backupFile_}), tile({sharesNeeded_, sharesTotal_, sharesButton_}), backupDone_, backupLater_});
}

QWidget *MainWindow::buildRestore() {
    restoreTitle_ = label(true);
    restoreCode_ = new QLineEdit;
    restoreError_ = label();
    restoreConfirm_ = new QPushButton;
    restoreBack_ = new QPushButton;
    restoreFile_ = new QPushButton;
    restorePassword_ = new QLineEdit;
    restorePassword_->setEchoMode(QLineEdit::Password);
    connect(restoreFile_, &QPushButton::clicked, this, [this] {
        const QString path = QFileDialog::getOpenFileName(this, strings_.get(QStringLiteral("simple.restore.file")));
        if (path.isEmpty()) return;
        QFile in(path);
        if (in.open(QIODevice::ReadOnly)) restoreCode_->setText(QString::fromUtf8(in.read(8192)).trimmed());
    });
    connect(restoreConfirm_, &QPushButton::clicked, this, [this] { restoreAccount(); });
    connect(restoreBack_, &QPushButton::clicked, this, [this] { showPage(Welcome); });
    return column({restoreBack_, restoreTitle_, tile({restoreCode_, restoreFile_, restorePassword_}), restoreError_, restoreConfirm_});
}

QWidget *MainWindow::buildSettings() {
    settingsTitle_ = label(true);
    offersButton_ = new QPushButton;
    connect(offersButton_, &QPushButton::clicked, this, [this] {
        refreshOffers();
        showPage(OffersPage);
    });
    bridge_ = new SwitchButton;
    background_ = new SwitchButton;
    expert_ = new QPushButton;
    settingsBackup_ = new QPushButton;
    expertInfo_ = label();
    limitsInfo_ = label();
    limitsEdit_ = new QLineEdit;
    limitsSave_ = new QPushButton;
    limitsReset_ = new QPushButton;
    connectEdit_ = new QLineEdit;
    connectButton_ = new QPushButton;
    linksBox_ = new QWidget;
    auto *linksLayout = new QVBoxLayout(linksBox_);
    linksLayout->setContentsMargins(0, 0, 0, 0);
    linksLayout->setSpacing(6);
    svcPanel_ = new QWidget;
    auto *svcLayout = new QVBoxLayout(svcPanel_);
    svcLayout->setContentsMargins(0, 0, 0, 0);
    svcTitle_ = label(true);
    svcHint_ = label();
    svcList_ = new QListWidget;
    svcList_->setMaximumHeight(140);
    svcName_ = new QLineEdit;
    svcHost_ = new QLineEdit;
    svcPort_ = new QLineEdit;
    svcMesh_ = new QLineEdit;
    svcAccess_ = new QComboBox;
    svcAccess_->addItems({QString(), QString()});
    svcSave_ = new QPushButton;
    svcToggle_ = new QPushButton;
    svcRemove_ = new QPushButton;
    svcNew_ = new QPushButton;
    dynTitle_ = label(true);
    dynHint_ = label();
    dynResult_ = label();
    dynUrl_ = new QLineEdit;
    dynSave_ = new QPushButton;
    dynNet_ = new QNetworkAccessManager(this);
    connect(dynSave_, &QPushButton::clicked, this, [this] {
        QString a;
        if (!client_.request({QStringLiteral("dyndns-set"), dynUrl_->text().trimmed()}, &a)) return;
        const Note saved = ControlClient::parseNote(a);
        notify(saved);
        if (saved.ok) updateDynDns();
    });
    connect(&dynTimer_, &QTimer::timeout, this, &MainWindow::updateDynDns);
    dynTimer_.start(10 * 60 * 1000);
    QTimer::singleShot(20 * 1000, this, &MainWindow::updateDynDns);
    pubTitle_ = label(true);
    pubHint_ = label();
    pubState_ = label();
    pubWhere_ = new QLineEdit;
    pubSave_ = new QPushButton;
    connect(pubSave_, &QPushButton::clicked, this, [this] {
        QString a;
        if (client_.request({QStringLiteral("public-set"), pubWhere_->text().trimmed()}, &a)) notify(ControlClient::parseNote(a));
    });
    updTitle_ = label(true);
    updHint_ = label();
    updState_ = label();
    updAuto_ = new SwitchButton;
    updFetch_ = new QPushButton;
    updInstall_ = new QPushButton;
    connect(updInstall_, &QPushButton::clicked, this, [this] {
        QString a;
        if (client_.request({QStringLiteral("update-install")}, &a)) notify(ControlClient::parseNote(a));
    });
    connect(updAuto_, &QAbstractButton::toggled, this, [this](bool on) {
        QString a;
        if (!updBusy_ && client_.request({QStringLiteral("update-set"), on ? QStringLiteral("on") : QStringLiteral("off")}, &a)) notify(ControlClient::parseNote(a));
    });
    connect(updFetch_, &QPushButton::clicked, this, [this] {
        QString a;
        if (client_.request({QStringLiteral("update-approve")}, &a)) notify(ControlClient::parseNote(a));
    });
    ownTitle_ = label(true);
    ownHint_ = label();
    ownState_ = new ClickLabel;
    ownState_->setWordWrap(true);
    ownSecret_ = new QLineEdit;
    ownFile_ = new QLineEdit;
    ownChipCap_ = caption();
    ownBoardCap_ = caption();
    ownVersionCap_ = caption();
    ownChip_ = new QComboBox;
    ownBoard_ = new QComboBox;
    ownBoard_->addItem(QString());
    ownVersion_ = new QComboBox;
    ownChoose_ = new QPushButton;
    connect(ownChoose_, &QPushButton::clicked, this, [this] {
        const QString path = QFileDialog::getOpenFileName(this, strings_.get(QStringLiteral("expert.owner.file")));
        if (!path.isEmpty()) ownFile_->setText(path);
    });
    ownGenerate_ = new QPushButton;
    ownImport_ = new QPushButton;
    ownReveal_ = new QPushButton;
    ownAuthorize_ = new QPushButton;
    connect(ownGenerate_, &QPushButton::clicked, this, [this] {
        QString a;
        ownState_->setProperty("shown", false);
        // A stored secret is replaced only after a second press of the same button.
        QStringList request{QStringLiteral("owner-secret-new")};
        if (ownMaking_) request << QStringLiteral("replace");
        if (!client_.request(request, &a)) return;
        const Note note = ControlClient::parseNote(a);
        notify(note);
        ownMaking_ = !note.ok && note.key == QLatin1String("expert.owner.exists.new");
    });
    connect(ownImport_, &QPushButton::clicked, this, [this] {
        QString a;
        ownState_->setProperty("shown", false);
        const QString hex = ownSecret_->text().trimmed();
        // A stored secret is replaced only after the second press with the same text.
        QStringList request{QStringLiteral("owner-secret-import"), hex};
        if (ownReplace_ == hex) request << QStringLiteral("replace");
        if (!client_.request(request, &a)) return;
        const Note note = ControlClient::parseNote(a);
        notify(note);
        if (!note.ok && note.key == QLatin1String("expert.owner.exists")) {
            ownReplace_ = hex;
            return;
        }
        ownReplace_.clear();
        ownSecret_->clear();
    });
    connect(ownReveal_, &QPushButton::clicked, this, [this] {
        QString a;
        if (!client_.request({QStringLiteral("owner-secret-reveal")}, &a)) return;
        for (const QString &line : a.split(QLatin1Char('\n'))) {
            const QStringList f = line.split(QLatin1Char('\t'));
            if (f.size() != 2 || f.at(0) != QLatin1String("secret")) continue;
            const QString hex = f.at(1);
            const QString head = strings_.get(QStringLiteral("expert.owner.reveal")) + QStringLiteral(": ") + hex + QLatin1Char('\n');
            ownState_->setProperty("shown", true);
            ownState_->setText(head + strings_.get(QStringLiteral("expert.owner.tapcopy")));
            ownState_->setCursor(Qt::PointingHandCursor);
            static_cast<ClickLabel *>(ownState_)->onClick = [this, hex, head] {
                if (!ownState_->property("shown").toBool()) return;
                QGuiApplication::clipboard()->setText(hex);
                ownState_->setText(head + strings_.get(QStringLiteral("expert.owner.copied")));
            };
        }
    });
    connect(ownAuthorize_, &QPushButton::clicked, this, [this] {
        if (ownChip_->count() == 0 || ownVersion_->count() == 0) return;
        QString a;
        if (client_.request({QStringLiteral("owner-authorize"), ownFile_->text().trimmed(), ownChip_->currentText(), QString::number(ownBoard_->currentIndex()), ownVersion_->currentText()}, &a))
            notify(ControlClient::parseNote(a));
    });
    logTitle_ = label(true);
    logView_ = new QPlainTextEdit;
    logView_->setReadOnly(true);
    logView_->setMaximumHeight(140);
    socksTitle_ = label(true);
    socksHint_ = label();
    socksPort_ = new QLineEdit;
    socksSave_ = new QPushButton;
    connect(socksSave_, &QPushButton::clicked, this, [this] {
        QString a;
        const QString port = socksPort_->text().trimmed().isEmpty() ? QStringLiteral("0") : socksPort_->text().trimmed();
        if (client_.request({QStringLiteral("socks-set"), port}, &a)) notify(ControlClient::parseNote(a));
    });
    for (QWidget *w : {static_cast<QWidget *>(svcTitle_), static_cast<QWidget *>(svcHint_), static_cast<QWidget *>(svcList_), static_cast<QWidget *>(svcToggle_), static_cast<QWidget *>(svcRemove_),
                       static_cast<QWidget *>(svcNew_), static_cast<QWidget *>(svcName_), static_cast<QWidget *>(svcHost_), static_cast<QWidget *>(svcPort_), static_cast<QWidget *>(svcMesh_),
                       static_cast<QWidget *>(svcAccess_), static_cast<QWidget *>(svcSave_), static_cast<QWidget *>(socksTitle_), static_cast<QWidget *>(socksHint_),
                       static_cast<QWidget *>(socksPort_), static_cast<QWidget *>(socksSave_), static_cast<QWidget *>(dynTitle_), static_cast<QWidget *>(dynHint_),
                       static_cast<QWidget *>(dynUrl_), static_cast<QWidget *>(dynSave_), static_cast<QWidget *>(dynResult_),
                       static_cast<QWidget *>(pubTitle_), static_cast<QWidget *>(pubHint_), static_cast<QWidget *>(pubWhere_), static_cast<QWidget *>(pubState_), static_cast<QWidget *>(pubSave_),
                       static_cast<QWidget *>(updTitle_), static_cast<QWidget *>(updHint_), static_cast<QWidget *>(updAuto_), static_cast<QWidget *>(updState_), static_cast<QWidget *>(updFetch_), static_cast<QWidget *>(updInstall_),
                       static_cast<QWidget *>(ownTitle_), static_cast<QWidget *>(ownHint_), static_cast<QWidget *>(ownState_), static_cast<QWidget *>(ownSecret_), static_cast<QWidget *>(ownGenerate_), static_cast<QWidget *>(ownImport_), static_cast<QWidget *>(ownReveal_), static_cast<QWidget *>(ownFile_), static_cast<QWidget *>(ownChoose_), static_cast<QWidget *>(ownChipCap_), static_cast<QWidget *>(ownChip_), static_cast<QWidget *>(ownBoardCap_), static_cast<QWidget *>(ownBoard_), static_cast<QWidget *>(ownVersionCap_), static_cast<QWidget *>(ownVersion_), static_cast<QWidget *>(ownAuthorize_),
                       static_cast<QWidget *>(logTitle_), static_cast<QWidget *>(logView_)})
        svcLayout->addWidget(w);
    svcHost_->setText(QStringLiteral("127.0.0.1"));
    svcSave_->setProperty("primary", true);
    connect(svcList_, &QListWidget::itemClicked, this, [this](QListWidgetItem *item) {
        const QStringList f = item->data(Qt::UserRole).toStringList();
        if (f.size() < 7) return;
        svcEditing_ = f.at(1);
        svcMesh_->setText(f.at(1));
        svcName_->setText(svcUnescape(f.at(2)));
        svcHost_->setText(f.at(3));
        svcPort_->setText(f.at(4));
        svcAccess_->setCurrentIndex(f.at(5) == QLatin1String("1") ? 1 : 0);
        svcToggle_->setText(strings_.get(f.at(6) == QLatin1String("1") ? QStringLiteral("expert.svc.off") : QStringLiteral("expert.svc.on")));
    });
    connect(svcNew_, &QPushButton::clicked, this, [this] {
        svcEditing_.clear();
        svcList_->clearSelection();
        svcName_->clear();
        svcMesh_->clear();
        svcPort_->clear();
        svcHost_->setText(QStringLiteral("127.0.0.1"));
        svcAccess_->setCurrentIndex(0);
    });
    connect(svcSave_, &QPushButton::clicked, this, [this] {
        QString a;
        if (!client_.request({QStringLiteral("service-save"), svcEditing_, svcEscape(svcName_->text().trimmed()), svcHost_->text().trimmed(), svcPort_->text().trimmed(), svcMesh_->text().trimmed(),
                              svcAccess_->currentIndex() == 1 ? QStringLiteral("everyone") : QStringLiteral("contacts")}, &a)) return;
        const Note note = ControlClient::parseNote(a);
        notify(note);
        if (note.ok) {
            svcEditing_ = svcMesh_->text().trimmed();
            refreshServices();
        }
    });
    connect(svcToggle_, &QPushButton::clicked, this, [this] {
        QListWidgetItem *item = svcList_->currentItem();
        if (!item) return;
        const QStringList f = item->data(Qt::UserRole).toStringList();
        QString a;
        if (f.size() >= 7 && client_.request({QStringLiteral("service-enable"), f.at(1), f.at(6) == QLatin1String("1") ? QStringLiteral("0") : QStringLiteral("1")}, &a)) notify(ControlClient::parseNote(a));
        refreshServices();
    });
    connect(svcRemove_, &QPushButton::clicked, this, [this] {
        QListWidgetItem *item = svcList_->currentItem();
        if (!item) return;
        const QStringList f = item->data(Qt::UserRole).toStringList();
        QString a;
        if (f.size() >= 2 && client_.request({QStringLiteral("service-remove"), f.at(1)}, &a)) notify(ControlClient::parseNote(a));
        svcNew_->click();
        refreshServices();
    });
    connect(limitsSave_, &QPushButton::clicked, this, [this] {
        const QStringList n = limitsEdit_->text().simplified().split(QLatin1Char(' '));
        if (n.size() != 4) return;
        QString a;
        if (client_.request({QStringLiteral("set-limits"), n[0], n[1], n[2], n[3]}, &a)) notify(ControlClient::parseNote(a));
    });
    connect(limitsReset_, &QPushButton::clicked, this, [this] {
        QString a;
        if (client_.request({QStringLiteral("limits-reset")}, &a)) {
            notify(ControlClient::parseNote(a));
            limitsEdit_->clear();
        }
    });
    connect(connectButton_, &QPushButton::clicked, this, [this] {
        QString a;
        if (client_.request({QStringLiteral("connect"), connectEdit_->text().trimmed()}, &a)) notify(ControlClient::parseNote(a));
        connectEdit_->clear();
        linksSig_.clear();
        refresh();
    });
    versionLabel_ = label();
    nickLabel_ = label();
    nickHint_ = label();
    nickEdit_ = new QLineEdit;
    nickSave_ = new QPushButton;
    settingsBack_ = new QPushButton;
    connect(nickSave_, &QPushButton::clicked, this, [this] { notify(client_.setNick(nickEdit_->text().trimmed())); });
        connect(bridge_, &QAbstractButton::clicked, this, [this](bool on) { client_.setSettings(on, expertOn_); });
    connect(background_, &QAbstractButton::clicked, this, [this](bool on) { toggleBackground(on); });
    connect(expert_, &QPushButton::clicked, this, [this] {
        if (expertOn_) {
            showPage(HomePage);
            return;
        }
        const bool on = true;
        if (on) {
            QMessageBox box(this);
            box.setText(strings_.get(QStringLiteral("simple.expert.confirm")));
            QPushButton *yes = box.addButton(strings_.get(QStringLiteral("simple.expert.on")), QMessageBox::AcceptRole);
            box.addButton(strings_.get(QStringLiteral("simple.expert.cancel")), QMessageBox::RejectRole);
            box.exec();
            if (box.clickedButton() != yes) return;
        }
        client_.setSettings(bridge_->isChecked(), on);
        refresh();
    });
    connect(settingsBack_, &QPushButton::clicked, this, [this] { showPage(HomePage); });
    themeLabel_ = label();
    theme_ = new QComboBox;
    theme_->setAccessibleName(QStringLiteral("theme"));
    connect(theme_, QOverload<int>::of(&QComboBox::activated), this, [this](int index) {
        QSettings(QStringLiteral("IndieMesh"), QStringLiteral("IndieMesh")).setValue(QStringLiteral("theme"), theme_->itemData(index).toString());
        applyTheme();
        refresh();
    });
    styleLabel_ = label();
    style_ = new QComboBox;
    style_->setAccessibleName(QStringLiteral("chatstyle"));
    connect(style_, QOverload<int>::of(&QComboBox::activated), this, [this](int index) {
        QSettings(QStringLiteral("IndieMesh"), QStringLiteral("IndieMesh")).setValue(QStringLiteral("chatstyle"), style_->itemData(index).toString());
        for (ChatWindow *w : chats_) if (w) w->reload();
        for (ChatWindow *w : roomWindows_) if (w) w->reload();
    });
    languageLabel_ = label();
    language_ = new QComboBox;
    language_->setAccessibleName(QStringLiteral("language"));
    connect(language_, QOverload<int>::of(&QComboBox::activated), this, [this](int index) {
        const QString code = language_->itemData(index).toString();
        QSettings(QStringLiteral("IndieMesh"), QStringLiteral("IndieMesh")).setValue(QStringLiteral("lang"), code);
        setLanguage(code.isEmpty() ? Strings::systemLanguage() : code);
    });
    backgroundHint_ = label();
    expertHint_ = label();
    connect(settingsBackup_, &QPushButton::clicked, this, [this] {
        backupCode_->setPlainText(client_.recoveryCode());
        showPage(BackupPage);
    });
    expertTile_ = tile({expertInfo_, limitsInfo_, limitsEdit_, limitsSave_, limitsReset_, svcPanel_, connectEdit_, connectButton_, linksBox_});
    return column({settingsBack_, settingsTitle_, tile({languageLabel_, language_, themeLabel_, theme_, styleLabel_, style_}), tile({offersButton_, bridge_, background_, backgroundHint_}), tile({expert_, expertHint_}), expertTile_, tile({nickLabel_, nickEdit_, nickHint_, nickSave_}), settingsBackup_, versionLabel_});
}

void MainWindow::applyTexts() {
    auto t = [this](const char *key) { return strings_.get(QString::fromLatin1(key)); };
    welcomeTitle_->setText(t("simple.welcome.title"));
    welcomeBody_->setText(t("simple.welcome.body"));
    start_->setText(t("simple.welcome.start"));
    restoreLink_->setText(t("simple.welcome.restore"));
    addressLabel_->setText(t("simple.home.my_address"));
    navChats_->setText(t("simple.nav.chats"));
    navPeople_->setText(t("simple.tile.contacts"));
    const char *statKeys[4] = {"simple.tile.contacts", "simple.tile.unread", "simple.tile.direct", "simple.tile.reachable"};
    for (int i = 0; i < 4; ++i) statNames_[i]->setText(t(statKeys[i]));
    navMe_->setText(t("simple.nav.me"));
    copy_->setText(t("simple.home.copy"));
    pair_->setText(t(pairing_ ? "simple.pair.hide" : "simple.pair.show"));
    pairHint_->setText(t("simple.pair.hint"));
    backupBanner_->setText(t("simple.backup.body"));
    backupNow_->setText(t("simple.backup.title"));
    contactsTitle_->setText(t("simple.contact.title"));
    search_->setPlaceholderText(t("simple.contacts.search"));
    contactMore_->setText(t("simple.contact.more"));
    capTitle_->setText(t("simple.caps.title"));
    capHint_->setText(t("simple.caps.hint"));
    capRelay_->setText(t("simple.caps.relay"));
    capRelayHint_->setText(t("simple.caps.relay.hint"));
    capInternet_->setText(t("simple.caps.internet"));
    capInternetHint_->setText(t("simple.caps.internet.hint"));
    contactFavourite_->setText(t("simple.contact.favorite"));
    add_->setText(t("simple.home.add"));
    settings_->setText(t("simple.settings.title"));
    roomsButton_->setText(t("simple.room.rooms"));
    linksButton_->setText(t("simple.links.title"));
    linksTitle_->setText(t("simple.links.title"));
    linksBack_->setText(QStringLiteral("\u2190 ") + t("simple.dialog.back"));
    addAddress_->setPlaceholderText(t("simple.add.paste"));
    addName_->setPlaceholderText(t("simple.add.name"));
    addMessage_->setPlaceholderText(t("simple.add.message"));
    addConfirm_->setText(t("simple.home.add"));
    addIpHint_->setText(t("simple.add.ip.hint"));
    addBack_->setText(QStringLiteral("\u2190 ") + t("simple.dialog.back"));
    roomsTitle_->setText(t("simple.room.rooms"));
    roomsNewTitle_->setText(t("simple.room.new"));
    roomsJoinTitle_->setText(t("simple.room.join"));
    roomName_->setPlaceholderText(t("simple.room.name"));
    roomHours_->setPlaceholderText(t("simple.room.hours"));
    roomInvite_->setPlaceholderText(t("simple.room.invite"));
    roomHoursHint_->setText(t("simple.room.hours.hint"));
    roomCreate_->setText(t("simple.room.new"));
    roomJoin_->setText(t("simple.room.join"));
    roomsOpen_->setText(t("simple.chat.open"));
    roomsBack_->setText(QStringLiteral("\u2190 ") + t("simple.dialog.back"));
    for (ChatWindow *w : roomWindows_) w->applyTexts();
    contactChat_->setText(t("simple.chat.open"));
    contactRename_->setText(t("simple.contact.rename"));
    for (ChatWindow *w : chats_) w->applyTexts();
    contactBlock_->setText(t("simple.contact.block"));
    contactRemove_->setText(t("simple.contact.remove"));
    contactBack_->setText(QStringLiteral("\u2190 ") + t("simple.dialog.back"));
    backupTitle_->setText(t("simple.backup.title"));
    backupBody_->setText(t("simple.backup.body") + QStringLiteral("\n\n") + t("simple.backup.warn"));
    backupCopy_->setText(t("simple.home.copy"));
    backupDone_->setText(t("simple.backup.confirm"));
    backupLater_->setText(t("simple.backup.later"));
    backupFileHint_->setText(t("simple.backup.file.hint"));
    backupPassword_->setPlaceholderText(t("simple.backup.password"));
    backupFile_->setText(t("simple.backup.file"));
    sharesNeeded_->setPlaceholderText(t("simple.backup.needed"));
    sharesTotal_->setPlaceholderText(t("simple.backup.total"));
    sharesButton_->setText(t("simple.backup.friends"));
    restorePassword_->setPlaceholderText(t("simple.restore.password"));
    restoreFile_->setText(t("simple.restore.file"));
    restoreTitle_->setText(t("simple.restore.title"));
    restoreCode_->setPlaceholderText(t("simple.restore.code"));
    restoreConfirm_->setText(t("simple.restore.start"));
    restoreBack_->setText(QStringLiteral("\u2190 ") + t("simple.dialog.back"));
    settingsTitle_->setText(t("simple.settings.title"));
    settingsBackup_->setText(t("simple.backup.title"));
    offersButton_->setText(t("simple.offers.title"));
    offersTitle_->setText(t("simple.offers.title"));
    offersIntro_->setText(t("simple.offers.intro"));
    relay_->setText(t("simple.settings.relay"));
    relayHint_->setText(t("simple.settings.relay.hint"));
    internet_->setText(t("simple.offers.internet"));
    internetHint_->setText(t("simple.offers.internet.hint"));
    proxy_->setText(t("simple.offers.proxy"));
    proxyHint_->setText(t("simple.offers.proxy.hint"));
    programsTitle_->setText(t("simple.offers.programs"));
    programsHint_->setText(t("simple.offers.programs.hint"));
    offersNote_->setText(t("simple.offers.pc"));
    offersBack_->setText(QStringLiteral("\u2190 ") + t("simple.dialog.back"));
    bridge_->setText(t("simple.settings.bridge"));
    background_->setText(t("simple.settings.background"));
    background_->setToolTip(t("simple.settings.background.hint"));
    backgroundHint_->setText(t("simple.settings.background.hint"));
    expertHint_->setText(t("simple.settings.expert.hint"));
    if (trayOpen_) trayOpen_->setText(t("simple.tray.open"));
    if (trayQuit_) trayQuit_->setText(t("simple.tray.quit"));
    nearbyTitle_->setText(t("simple.add.nearby"));
    populationTitle_->setText(t("simple.contact.population"));
    addTitle_->setText(t("simple.home.add"));
    languageLabel_->setText(t("simple.settings.language"));
    themeLabel_->setText(t("simple.settings.theme"));
    styleLabel_->setText(t("simple.settings.chatstyle"));
    {
        const QSignalBlocker block(style_);
        style_->clear();
        style_->addItem(t("simple.settings.chatstyle.bubbles"), QString());
        style_->addItem(t("simple.settings.chatstyle.lines"), QStringLiteral("lines"));
        style_->setCurrentIndex(std::max(0, style_->findData(QSettings(QStringLiteral("IndieMesh"), QStringLiteral("IndieMesh")).value(QStringLiteral("chatstyle")).toString())));
    }
    {
        const QSignalBlocker block(theme_);
        theme_->clear();
        theme_->addItem(t("simple.settings.language.system"), QString());
        theme_->addItem(t("simple.settings.theme.light"), QStringLiteral("light"));
        theme_->addItem(t("simple.settings.theme.dark"), QStringLiteral("dark"));
        theme_->setCurrentIndex(std::max(0, theme_->findData(themeChoice())));
    }
    {
        static const QList<QPair<QString, QString>> names = {
            {QStringLiteral("de"), QStringLiteral("Deutsch")}, {QStringLiteral("en"), QStringLiteral("English")},
            {QStringLiteral("es"), QStringLiteral("Espa\u00f1ol")}, {QStringLiteral("fr"), QStringLiteral("Fran\u00e7ais")},
            {QStringLiteral("it"), QStringLiteral("Italiano")}, {QStringLiteral("ja"), QStringLiteral("\u65e5\u672c\u8a9e")},
            {QStringLiteral("nl"), QStringLiteral("Nederlands")}, {QStringLiteral("pl"), QStringLiteral("Polski")},
            {QStringLiteral("pt"), QStringLiteral("Portugu\u00eas")}, {QStringLiteral("ru"), QStringLiteral("\u0420\u0443\u0441\u0441\u043a\u0438\u0439")},
            {QStringLiteral("tr"), QStringLiteral("T\u00fcrk\u00e7e")}, {QStringLiteral("zh"), QStringLiteral("\u4e2d\u6587")}};
        const QString chosen = QSettings(QStringLiteral("IndieMesh"), QStringLiteral("IndieMesh")).value(QStringLiteral("lang")).toString();
        const QSignalBlocker block(language_);
        language_->clear();
        language_->addItem(t("simple.settings.language.system"), QString());
        for (const auto &n : names) language_->addItem(n.second, n.first);
        language_->setCurrentIndex(std::max(0, language_->findData(chosen)));
    }
    expert_->setText(t(expertOn_ ? "simple.expert.off" : "simple.settings.expert"));
    expert_->setToolTip(t("simple.settings.expert.hint"));
    svcTitle_->setText(t("expert.svc.title"));
    dynTitle_->setText(t("expert.dyndns.title"));
    dynHint_->setText(t("expert.dyndns.hint"));
    dynUrl_->setPlaceholderText(t("expert.dyndns.url"));
    dynSave_->setText(t("simple.dialog.save"));
    showDynResult();
    pubTitle_->setText(t("expert.public.title"));
    pubHint_->setText(t("expert.public.hint"));
    pubWhere_->setPlaceholderText(t("expert.public.field"));
    pubSave_->setText(t("simple.dialog.save"));
    updTitle_->setText(t("expert.update.title"));
    updHint_->setText(t("expert.update.hint"));
    updAuto_->setText(t("expert.update.auto"));
    updFetch_->setText(t("expert.update.approve"));
    updInstall_->setText(t("expert.update.install"));
    ownTitle_->setText(t("expert.owner.title"));
    ownHint_->setText(t("expert.owner.hint"));
    ownGenerate_->setText(t("expert.owner.generate"));
    ownImport_->setText(t("expert.owner.import"));
    ownReveal_->setText(t("expert.owner.reveal"));
    ownAuthorize_->setText(t("expert.owner.authorize"));
    ownChoose_->setText(t("expert.owner.choose"));
    ownSecret_->setPlaceholderText(t("expert.owner.import"));
    ownFile_->setPlaceholderText(t("expert.owner.file"));
    ownChipCap_->setText(t("expert.owner.chip"));
    ownBoardCap_->setText(t("expert.owner.board"));
    ownVersionCap_->setText(t("expert.owner.version"));
    ownBoard_->setItemText(0, t("expert.owner.board.any"));
    logTitle_->setText(t("expert.log.title"));
    socksTitle_->setText(t("expert.socks.title"));
    socksHint_->setText(t("expert.socks.hint"));
    socksPort_->setPlaceholderText(t("expert.socks.port"));
    socksSave_->setText(t("simple.dialog.save"));
    svcHint_->setText(t("expert.svc.hint"));
    svcName_->setPlaceholderText(t("expert.svc.name"));
    svcHost_->setPlaceholderText(t("expert.svc.host"));
    svcPort_->setPlaceholderText(t("expert.svc.port"));
    svcMesh_->setPlaceholderText(t("expert.svc.mesh"));
    svcAccess_->setItemText(0, t("expert.svc.contacts"));
    svcAccess_->setItemText(1, t("expert.svc.everyone"));
    svcSave_->setText(t("simple.dialog.save"));
    svcNew_->setText(t("expert.svc.add"));
    svcToggle_->setText(t("expert.svc.on"));
    svcRemove_->setText(t("expert.svc.remove"));
    limitsSave_->setText(t("expert.save"));
    limitsReset_->setText(t("expert.defaults"));
    limitsEdit_->setPlaceholderText(QStringLiteral("16 32 16384 0"));
    connectButton_->setText(t("expert.run"));
    connectEdit_->setPlaceholderText(t("expert.connect"));
    linksSig_.clear();
    expertInfo_->setText(client_.dataDir());
    versionLabel_->setText(strings_.format(QStringLiteral("simple.version"), {{QStringLiteral("version"), QStringLiteral(INDIEMESH_VERSION)}}));
    settingsBack_->setText(QStringLiteral("\u2190 ") + t("simple.dialog.back"));
    nickLabel_->setText(t("simple.settings.nick"));
    nickEdit_->setPlaceholderText(t("simple.settings.nick"));
    nickHint_->setText(t("simple.settings.nick.hint"));
    nickSave_->setText(t("simple.dialog.save"));
    for (QLineEdit *edit : findChildren<QLineEdit *>()) {
        auto *caption = edit->property("caption").value<QLabel *>();
        if (!caption) continue;
        const QString text = edit->placeholderText();
        caption->setText(text);
        caption->setVisible(!text.isEmpty() && text.at(0).isLetter());
    }
    refresh();
}

void MainWindow::setLanguage(const QString &lang) {
    strings_ = Strings(lang);
    applyTexts();
}

void MainWindow::showPage(Page page) {
    stack_->setCurrentIndex(page);
}

MainWindow::Page MainWindow::current() const {
    return static_cast<Page>(stack_->currentIndex());
}

QWidget *MainWindow::pageWidget(Page page) const {
    return stack_->widget(page);
}

// The own contact link as a QR code; the node draws the rows, this paints them.
void MainWindow::showCode() {
    QString answer;
    QStringList request{QStringLiteral("qr")};
    if (pairing_) request << QStringLiteral("pair");
    if (!client_.request(request, &answer)) return;
    const QStringList lines = answer.split(QLatin1Char('\n'), Qt::SkipEmptyParts);
    QStringList rows;
    for (const QString &line : lines)
        if (line.startsWith(QStringLiteral("qr\t"))) rows << line.mid(3);
    const int n = rows.size();
    if (n == 0) return;
    const int quiet = 4, scale = 6, side = n + 2 * quiet;
    QImage image(side, side, QImage::Format_RGB32);
    image.fill(Qt::white);
    for (int y = 0; y < n; ++y)
        for (int x = 0; x < n && x < rows[y].size(); ++x)
            if (rows[y][x] == QLatin1Char('1')) image.setPixel(x + quiet, y + quiet, qRgb(0, 0, 0));
    qr_->setPixmap(QPixmap::fromImage(image.scaled(side * scale, side * scale, Qt::KeepAspectRatio, Qt::FastTransformation)));
    qr_->setAccessibleName(strings_.get(QStringLiteral("simple.home.my_address")));
    pairHint_->setVisible(pairing_);
    pair_->setText(strings_.get(pairing_ ? QStringLiteral("simple.pair.hide") : QStringLiteral("simple.pair.show")));
}

QString MainWindow::contactState(const Contact &c) const {
    if (c.blocked) return strings_.get(QStringLiteral("simple.contact.blocked"));
    if (c.repair) return strings_.get(QStringLiteral("simple.contact.repair"));
    if (c.online) return strings_.get(QStringLiteral("simple.contact.online"));
    if (c.ago < 0) return strings_.get(QStringLiteral("simple.contact.offline"));
    QString when;
    if (c.ago < 90) when = strings_.get(QStringLiteral("simple.ago.now"));
    else if (c.ago < 3600) when = strings_.format(QStringLiteral("simple.ago.minutes"), {{QStringLiteral("n"), int(c.ago / 60)}});
    else if (c.ago < 86400) when = strings_.format(QStringLiteral("simple.ago.hours"), {{QStringLiteral("n"), int(c.ago / 3600)}});
    else when = strings_.format(QStringLiteral("simple.ago.days"), {{QStringLiteral("n"), int(c.ago / 86400)}});
    return strings_.format(QStringLiteral("simple.contact.seen"), {{QStringLiteral("when"), when}});
}

void MainWindow::refresh() {
    const Home home = client_.home();
    if (!home.valid) {
        status_->setText(strings_.get(QStringLiteral("simple.error.no_node")));
        return;
    }
    if (home.unread > last_.unread && tray_ && tray_->isVisible()) {
        tray_->showMessage(QStringLiteral("IndieMesh"),
                           strings_.format(QStringLiteral("simple.chat.new"), {{QStringLiteral("count"), home.unread}}));
    }
    if (tray_) {
        tray_->setToolTip(home.unread > 0 ? QStringLiteral("IndieMesh \u2022 ")
                              + strings_.format(QStringLiteral("simple.chat.new"), {{QStringLiteral("count"), home.unread}})
                                          : QStringLiteral("IndieMesh"));
    }
    last_ = home;
    statValues_[0]->setText(QString::number(home.contacts.size()));
    statValues_[1]->setText(QString::number(home.unread));
    {
        QString network;
        int direct = 0;
        QString reachable = QStringLiteral("0");
        if (client_.request({QStringLiteral("network")}, &network)) {
            for (const QString &line : network.split(QLatin1Char('\n'))) {
                const QStringList f = line.split(QLatin1Char('\t'));
                if (f.size() >= 2 && f.at(0) == QLatin1String("neighbour") && !(f.size() >= 4 && f.at(3) == QLatin1String("routed"))) ++direct;
                if (f.size() == 2 && f.at(0) == QLatin1String("routes") && !f.at(1).isEmpty()) reachable = f.at(1);
            }
        }
        statValues_[2]->setText(QString::number(direct));
        statValues_[3]->setText(reachable);
    }
    // Waiting requests stay above the list until the user answers or they expire.
    QString signature;
    for (const QStringList &r : home.requests) signature += r.at(0) + QLatin1Char('\n') + r.at(2) + QLatin1Char('\n');
    if (signature != requestsSignature_) {
        requestsSignature_ = signature;
        qDeleteAll(requestsBox_->findChildren<QWidget *>(QString(), Qt::FindDirectChildrenOnly));
        auto *box = static_cast<QVBoxLayout *>(requestsBox_->layout());
        if (!home.requests.isEmpty()) {
            auto *heading = label(true);
            heading->setText(strings_.get(QStringLiteral("simple.request.heading")) + QStringLiteral(" (%1)").arg(home.requests.size()));
            box->addWidget(heading);
        }
        for (const QStringList &r : home.requests) {
            const QString address = r.at(0), nick = r.at(1);
            auto *name = label(true);
            name->setText(nick.isEmpty() ? address : nick);
            auto *shortLine = label();
            shortLine->setProperty("muted", true);
            shortLine->setText(nick.isEmpty() ? address : shortName(nick, address));
            auto *message = label();
            message->setText(r.at(2));
            auto *accept = new QPushButton(strings_.get(QStringLiteral("simple.request.accept")));
            accept->setProperty("primary", true);
            auto *ignore = new QPushButton(strings_.get(QStringLiteral("simple.request.decline")));
            auto *block = new QPushButton(strings_.get(QStringLiteral("simple.contact.block")));
            auto answer = [this, address](const QStringList &command) {
                return [this, address, command] {
                    QString ignored;
                    client_.request(command, &ignored);
                    refresh();
                };
            };
            connect(accept, &QPushButton::clicked, this, answer({QStringLiteral("request-accept"), address, nick}));
            connect(ignore, &QPushButton::clicked, this, answer({QStringLiteral("request-decline"), address}));
            connect(block, &QPushButton::clicked, this, answer({QStringLiteral("block"), address}));
            auto *row = new QWidget;
            row->setObjectName(QStringLiteral("plain"));
            auto *rl = new QHBoxLayout(row);
            rl->setContentsMargins(0, 0, 0, 0);
            for (QPushButton *b : {accept, ignore, block}) rl->addWidget(b);
            box->addWidget(tile({name, shortLine, message, row}));
        }
    }
    navPeople_->setText(strings_.get(QStringLiteral("simple.tile.contacts")) + (home.requests.isEmpty() ? QString() : QStringLiteral(" (%1)").arg(home.requests.size())));
    myName_->setText(home.shortName.isEmpty() ? QString() : strings_.get(QStringLiteral("simple.home.my_name")) + QStringLiteral(": ") + home.shortName);
    myName_->setVisible(!home.shortName.isEmpty());
    status_->setText(strings_.get(home.statusKey));
    if (addressValue_->text() != home.address) {
        addressValue_->setText(home.address);
        showCode();
    }
    backupBanner_->setVisible(home.backupDue);
    backupNow_->setVisible(home.backupDue);
    relay_->setChecked(home.relay);
    bridge_->setChecked(home.bridge);
    expertOn_ = home.expert;
    expert_->setText(strings_.get(home.expert ? QStringLiteral("simple.expert.off") : QStringLiteral("simple.settings.expert")));
    for (QWidget *w : {static_cast<QWidget *>(limitsInfo_), static_cast<QWidget *>(limitsEdit_), static_cast<QWidget *>(limitsSave_), static_cast<QWidget *>(limitsReset_),
                       static_cast<QWidget *>(connectEdit_), static_cast<QWidget *>(connectButton_), static_cast<QWidget *>(linksBox_)})
        w->setVisible(home.expert);
    expertInfo_->setVisible(home.expert);
    expertTile_->setVisible(home.expert);
    svcPanel_->setVisible(home.expert);
    if (home.expert && current() == SettingsPage) {
        refreshServices();
        QString socksAnswer;
        if (!socksPort_->hasFocus() && client_.request({QStringLiteral("socks")}, &socksAnswer)) {
            for (const QString &line : socksAnswer.split(QLatin1Char('\n'))) {
                const QStringList f = line.split(QLatin1Char('\t'));
                if (f.size() == 2 && f.at(0) == QLatin1String("socks")) socksPort_->setText(f.at(1));
            }
        }
        QString pubAnswer;
        if (!pubWhere_->hasFocus() && client_.request({QStringLiteral("public")}, &pubAnswer)) {
            for (const QString &line : pubAnswer.split(QLatin1Char('\n'))) {
                const QStringList f = line.split(QLatin1Char('\t'));
                if (f.size() == 2 && f.at(0) == QLatin1String("public")) pubWhere_->setText(f.at(1));
                if (f.size() == 2 && f.at(0) == QLatin1String("state"))
                    pubState_->setText(strings_.get(f.at(1) == QLatin1String("open")     ? QStringLiteral("expert.public.open")
                                                    : f.at(1) == QLatin1String("closed") ? QStringLiteral("expert.public.closed")
                                                                                         : QStringLiteral("expert.public.unknown")));
            }
        }
        QString updAnswer;
        if (client_.request({QStringLiteral("update")}, &updAnswer)) {
            QString kind, newer, running, file, carried;
            bool autoOn = false, selfUpdating = true;
            for (const QString &line : updAnswer.split(QLatin1Char('\n'))) {
                const QStringList f = line.split(QLatin1Char('\t'));
                if (f.size() != 2) continue;
                if (f.at(0) == QLatin1String("auto")) autoOn = f.at(1) == QLatin1String("1");
                if (f.at(0) == QLatin1String("full")) selfUpdating = f.at(1) == QLatin1String("1");
                if (f.at(0) == QLatin1String("state")) kind = f.at(1);
                if (f.at(0) == QLatin1String("newer")) newer = f.at(1);
                if (f.at(0) == QLatin1String("running")) running = f.at(1);
                if (f.at(0) == QLatin1String("file")) file = f.at(1);
                if (f.at(0) == QLatin1String("carry")) carried += QLatin1Char(' ') + f.at(1) + QLatin1Char(';');
            }
            if (!kind.isEmpty()) {
                updBusy_ = true;
                updAuto_->setChecked(autoOn);
                updAuto_->setVisible(selfUpdating);
                updBusy_ = false;
                QString text = strings_.get(QStringLiteral("expert.update.") + kind);
                if (kind == QLatin1String("available") || kind == QLatin1String("notice")) text += QLatin1Char(' ') + newer;
                else if (kind == QLatin1String("ready")) text += QLatin1Char(' ') + file;
                else if (kind == QLatin1String("installed")) text += QLatin1Char(' ') + newer;
                else if (kind == QLatin1String("idle")) text += QLatin1Char(' ') + running;
                if (!carried.isEmpty()) text += QLatin1Char('\n') + strings_.get(QStringLiteral("expert.update.carrying")) + carried;
                updState_->setText(text);
                updFetch_->setVisible(kind == QLatin1String("available"));
                updInstall_->setVisible(kind == QLatin1String("ready"));
            }
        }
        if (ownChip_->count() == 0) {
            QString options;
            if (client_.request({QStringLiteral("owner-options")}, &options)) {
                for (const QString &line : options.split(QLatin1Char('\n'))) {
                    const QStringList f = line.split(QLatin1Char('\t'));
                    if (f.size() == 2 && f.at(0) == QLatin1String("target")) ownChip_->addItem(f.at(1));
                    if (f.size() == 2 && f.at(0) == QLatin1String("version")) ownVersion_->addItem(f.at(1));
                }
            }
        }
        QString ownAnswer;
        if (!ownState_->property("shown").toBool() && client_.request({QStringLiteral("owner-secret")}, &ownAnswer)) {
            QString fingerprint;
            for (const QString &line : ownAnswer.split(QLatin1Char('\n'))) {
                const QStringList f = line.split(QLatin1Char('\t'));
                if (f.size() == 2 && f.at(0) == QLatin1String("fingerprint")) fingerprint = f.at(1);
            }
            ownState_->setText(fingerprint.isEmpty() ? strings_.get(QStringLiteral("expert.owner.none")) : strings_.get(QStringLiteral("expert.owner.secret")) + QLatin1Char(' ') + fingerprint);
        }
        QString logAnswer;
        if (client_.request({QStringLiteral("log")}, &logAnswer)) {
            QStringList lines;
            for (const QString &line : logAnswer.split(QLatin1Char('\n'))) {
                const QStringList f = line.split(QLatin1Char('\t'));
                if (f.size() == 2 && f.at(0) == QLatin1String("line")) lines.prepend(f.at(1));
            }
            const QString text = lines.isEmpty() ? strings_.get(QStringLiteral("expert.log.empty")) : lines.join(QLatin1Char('\n'));
            if (logView_->toPlainText() != text) logView_->setPlainText(text);
        }
        QString limitsAnswer;
        if (client_.request({QStringLiteral("limits")}, &limitsAnswer) && !limitsEdit_->hasFocus()) {
            QStringList now, def;
            for (const QString &line : limitsAnswer.split(QLatin1Char('\n'))) {
                const QStringList f = line.split(QLatin1Char('\t'));
                if (f.size() == 5 && f.at(0) == QLatin1String("limits")) now = f.mid(1);
                if (f.size() == 5 && f.at(0) == QLatin1String("defaults")) def = f.mid(1);
            }
            if (now.size() == 4 && def.size() == 4) {
                limitsEdit_->setText(now.join(QLatin1Char(' ')));
                limitsInfo_->setText(strings_.format(QStringLiteral("expert.limits"), {{QStringLiteral("defaults"), def.join(QLatin1Char(' '))}}));
            }
        }
        QString answer;
        QString text = client_.dataDir();
        if (client_.request({QStringLiteral("network")}, &answer)) {
            fillLinks();
            text += QStringLiteral("\n\n") + strings_.get(QStringLiteral("expert.neighbours"));
            for (const QString &line : answer.split(QLatin1Char('\n'))) {
                const QStringList f = line.split(QLatin1Char('\t'));
                if (f.size() >= 3 && f.at(0) == QLatin1String("neighbour")) text += QStringLiteral("\n") + f.at(1) + QStringLiteral("  ") + (f.size() >= 4 ? f.at(3) + QStringLiteral(" ") : QString()) + f.at(2) + (f.size() >= 5 && !f.at(4).isEmpty() ? QStringLiteral(" v") + f.at(4) : QString());
                if (f.size() == 2 && f.at(0) == QLatin1String("routes")) text += QStringLiteral("\n") + strings_.get(QStringLiteral("expert.routes")) + QStringLiteral(": ") + f.at(1);
            }
            bool firstGateway = true;
            for (const QString &line : answer.split(QLatin1Char('\n'))) {
                const QStringList f = line.split(QLatin1Char('\t'));
                if (f.size() >= 4 && f.at(0) == QLatin1String("gateway")) {
                    if (firstGateway) text += QStringLiteral("\n\n") + strings_.get(QStringLiteral("expert.gateways"));
                    firstGateway = false;
                    text += QStringLiteral("\n") + f.at(1) + QStringLiteral("  ") + f.at(2) + QStringLiteral("  ")
                        + strings_.get(f.at(3) == QLatin1String("1") ? QStringLiteral("expert.gateway.yes") : QStringLiteral("expert.gateway.no"));
                }
            }
        }
        expertInfo_->setText(text);
    }
    if (current() == RoomsPage) refreshRooms();
    if (current() == LinksPage) refreshLinks();
    if (current() == HomePage) {
        fillContacts();
        navChats_->setText(strings_.get(QStringLiteral("simple.nav.chats")) + (home.unread > 0 ? QStringLiteral("  \u25CF %1").arg(home.unread) : QString()));
        convs_->clear();
        for (const Conversation &conv : client_.chats()) {
            QString name = conv.name;
            for (const Contact &c : home.contacts) {
                if (!conv.room && c.address == conv.address) name = c.name;
            }
            if (name.isEmpty()) continue;
            QString preview = conv.room && conv.preview.isEmpty() ? strings_.get(QStringLiteral("simple.chats.room.new")) : (conv.flags & 4) ? QString::fromUtf8("\xF0\x9F\x94\x94 ") + strings_.get(QStringLiteral("simple.chat.ping")) : conv.preview;
            if (conv.flags & 8) preview = QString::fromUtf8("\xF0\x9F\x93\x8E ") + conv.preview;
            if ((conv.flags & 1) && !(conv.flags & 8)) preview = ((conv.flags & 2) ? QStringLiteral("\u2713 ") : QStringLiteral("\u2026 ")) + preview;
            const QDateTime when = QDateTime::fromMSecsSinceEpoch(conv.timeMs);
            const QString stamp = conv.timeMs == 0 ? QString() : when.date() == QDate::currentDate() ? when.toString(QStringLiteral("HH:mm")) : QLocale().toString(when.date(), QLocale::ShortFormat);
            const QString badge = conv.unread > 0 ? QStringLiteral("  \u25CF %1").arg(conv.unread) : QString();
            auto *item = new QListWidgetItem(avatar(conv.room ? QStringLiteral("#") : name), name + (stamp.isEmpty() ? QString() : QStringLiteral("  \u00B7  ") + stamp) + badge + QLatin1Char('\n') + preview);
            if (conv.unread > 0) {
                QFont f = item->font();
                f.setBold(true);
                item->setFont(f);
            }
            item->setData(Qt::UserRole, conv.address);
            item->setData(Qt::UserRole + 1, name);
            item->setData(Qt::UserRole + 2, conv.room);
            convs_->addItem(item);
        }
        if (convs_->count() == 0) {
            auto *item = new QListWidgetItem(QStringLiteral("\n") + strings_.get(QStringLiteral("simple.chats.empty")));
            item->setFlags(Qt::NoItemFlags);
            item->setTextAlignment(Qt::AlignHCenter | Qt::AlignVCenter);
            convs_->addItem(item);
        }
    }
}

QString MainWindow::shortName(const QString &name, const QString &address) {
    const QString host = address.endsWith(QLatin1String(".indie")) ? address.left(address.size() - 6) : address;
    if (host.size() < 8 || name.contains(QLatin1Char('@'))) return name;
    return name + QLatin1Char('@') + host.left(3) + host.right(5) + QStringLiteral(".indie");
}

bool MainWindow::favourite(const QString &address) const {
    return QSettings(QStringLiteral("IndieMesh"), QStringLiteral("IndieMesh")).value(QStringLiteral("favorites")).toStringList().contains(address);
}

// The phone book: contacts online, favourites, then everybody from A to Z; the search narrows it.
void MainWindow::fillContacts() {
    const QSignalBlocker block(list_);
    list_->clear();
    rows_.clear();
    const QString needle = search_->text().trimmed().toLower();
    QVector<int> shown;
    for (int i = 0; i < last_.contacts.size(); ++i) {
        const Contact &c = last_.contacts.at(i);
        if (needle.isEmpty() || c.name.toLower().contains(needle) || shortName(c.name, c.address).toLower().contains(needle)) shown.append(i);
    }
    std::sort(shown.begin(), shown.end(), [this](int a, int b) {
        return QString::compare(last_.contacts.at(a).name, last_.contacts.at(b).name, Qt::CaseInsensitive) < 0;
    });
    auto heading = [this](const QString &text) {
        auto *item = new QListWidgetItem(text);
        item->setFlags(Qt::NoItemFlags);
        QFont f = item->font();
        f.setBold(true);
        item->setFont(f);
        list_->addItem(item);
        rows_.append(-1);
    };
    // A contact stands in one place only: the first group it belongs to.
    QSet<int> placed;
    for (int group = 0; group < 3; ++group) {
        QString letter;
        bool first = true;
        for (int i : shown) {
            const Contact &c = last_.contacts.at(i);
            if (group == 0 && !c.online) continue;
            if (group == 1 && !favourite(c.address)) continue;
            if (placed.contains(i)) continue;
            placed.insert(i);
            if (group == 2) {
                const QString l = c.name.isEmpty() ? QStringLiteral("#") : c.name.left(1).toUpper();
                if (l != letter) {
                    heading(l);
                    letter = l;
                }
            } else if (first) {
                heading(strings_.get(group == 0 ? QStringLiteral("simple.contact.online") : QStringLiteral("simple.contacts.favorites")));
                first = false;
            }
            const QString news = c.unread > 0
                ? strings_.format(QStringLiteral("simple.chat.new"), {{QStringLiteral("count"), c.unread}}) + QStringLiteral(" \u2022 ")
                : QString();
            auto *item = new QListWidgetItem(avatar(c.name, c.online), c.name + QLatin1Char('\n') + news + contactState(c) + QLatin1Char('\n') + shortName(c.name, c.address));
            list_->addItem(item);
            rows_.append(i);
        }
    }
    if (last_.contacts.isEmpty()) {
        auto *item = new QListWidgetItem(QStringLiteral("\n") + strings_.get(QStringLiteral("simple.home.empty")));
        item->setFlags(Qt::NoItemFlags);
        item->setTextAlignment(Qt::AlignHCenter | Qt::AlignVCenter);
        list_->addItem(item);
        rows_.append(-1);
    }
}

// The remembered addresses: each with a switch (off keeps it, but it is not dialled) and a remove button.
void MainWindow::fillLinks() {
    QString answer;
    if (!client_.request({QStringLiteral("links")}, &answer)) return;
    QVector<QStringList> links;
    QString sig;
    for (const QString &line : answer.split(QLatin1Char('\n'))) {
        const QStringList f = line.split(QLatin1Char('\t'));
        if (f.size() != 3 || f.at(0) != QLatin1String("link")) continue;
        links.append(f);
        sig += f.at(1) + QLatin1Char(' ') + f.at(2) + QLatin1Char('\n');
    }
    if (sig == linksSig_) return;
    linksSig_ = sig;
    auto *layout = linksBox_->layout();
    while (QLayoutItem *item = layout->takeAt(0)) {
        delete item->widget();
        delete item;
    }
    if (links.isEmpty()) return;
    auto *heading = caption();
    heading->setText(strings_.get(QStringLiteral("expert.links")));
    layout->addWidget(heading);
    for (const QStringList &f : links) {
        const QString target = f.at(1);
        auto *row = new QWidget;
        auto *line = new QHBoxLayout(row);
        line->setContentsMargins(0, 0, 0, 0);
        auto *on = new SwitchButton;
        on->setText(target);
        on->setChecked(f.at(2) == QLatin1String("1"));
        connect(on, &QAbstractButton::clicked, this, [this, target](bool enabled) {
            QString a;
            client_.request({QStringLiteral("link-enable"), target, enabled ? QStringLiteral("1") : QStringLiteral("0")}, &a);
            linksSig_.clear();
        });
        auto *remove = new QPushButton(strings_.get(QStringLiteral("simple.contact.remove")));
        remove->setFlat(true);
        remove->setStyleSheet(QStringLiteral("color: #d64545;"));
        connect(remove, &QPushButton::clicked, this, [this, target] {
            QString a;
            if (client_.request({QStringLiteral("unlink"), target}, &a)) notify(ControlClient::parseNote(a));
            linksSig_.clear();
            refresh();
        });
        line->addWidget(on, 1);
        line->addWidget(remove);
        layout->addWidget(row);
    }
}

void MainWindow::openContact(int row) {
    if (row < 0 || row >= last_.contacts.size()) return;
    selected_ = row;
    const Contact &c = last_.contacts.at(row);
    contactName_->setText(c.name);
    contactShort_->setText(shortName(c.name, c.address));
    contactFavourite_->setText(strings_.get(favourite(c.address) ? QStringLiteral("simple.contact.unfavorite") : QStringLiteral("simple.contact.favorite")));
    contactMorePanel_->setVisible(false);
    {
        QString answer;
        updBusy_ = true;
        capRelay_->setChecked(false);
        capInternet_->setChecked(false);
        capRelay_->setEnabled(false);
        capInternet_->setEnabled(false);
        if (client_.request({QStringLiteral("trust"), c.address}, &answer)) {
            for (const QString &line : answer.split(QLatin1Char('\n'))) {
                const QStringList f = line.split(QLatin1Char('\t'));
                if (f.size() != 5 || f.at(0) != QLatin1String("contact")) continue;
                capRelay_->setChecked(f.at(3) == QLatin1String("1"));
                capInternet_->setChecked(f.at(4) == QLatin1String("1"));
                capRelay_->setEnabled(true);
                capInternet_->setEnabled(true);
            }
        }
        updBusy_ = false;
    }
    contactAddress_->setText(c.address);
    populationList_->clear();
    for (const QString &entry : client_.population(c.address)) {
        auto *item = new QListWidgetItem(entry.section(QLatin1Char('\t'), 1));
        item->setData(Qt::UserRole, entry.section(QLatin1Char('\t'), 0, 0));
        item->setData(Qt::UserRole + 1, entry.section(QLatin1Char('\t'), 1).section(QLatin1Char('@'), 0, 0));
        populationList_->addItem(item);
    }
    populationTile_->setVisible(populationList_->count() > 0);
    contactState_->setText(contactState(c));
    contactBlock_->setText(strings_.get(c.blocked ? QStringLiteral("simple.contact.unblock") : QStringLiteral("simple.contact.block")));
    showPage(ContactPage);
}

void MainWindow::notify(const Note &note) {
    if (!note.ok) QMessageBox::warning(this, QStringLiteral("IndieMesh"), strings_.format(note.key, note.args));
}

void MainWindow::showError(QLabel *target, const Note &note) {
    target->setText(strings_.format(note.key, note.args));
}

void MainWindow::setupTray() {
    QApplication::setQuitOnLastWindowClosed(false);
    if (!QSystemTrayIcon::isSystemTrayAvailable()) return;
    tray_ = new QSystemTrayIcon(background::icon(palette().window().color().lightness() < 128), this);
    tray_->setToolTip(QStringLiteral("IndieMesh"));
    auto *menu = new QMenu(this);
    trayOpen_ = menu->addAction(QString());
    trayQuit_ = menu->addAction(QString());
    tray_->setContextMenu(menu);
    connect(trayOpen_, &QAction::triggered, this, [this] {
        showNormal();
        raise();
        activateWindow();
    });
    connect(trayQuit_, &QAction::triggered, this, [this] {
        tray_->hide();
        QApplication::quit();
    });
    connect(tray_, &QSystemTrayIcon::activated, this, [this](QSystemTrayIcon::ActivationReason reason) {
        if (reason == QSystemTrayIcon::Trigger || reason == QSystemTrayIcon::DoubleClick) trayOpen_->trigger();
    });
    tray_->setVisible(background_->isChecked());
}

bool MainWindow::hidesToTray() const {
    return tray_ && tray_->isVisible() && background_->isChecked();
}

void MainWindow::closeEvent(QCloseEvent *event) {
    if (hidesToTray()) {
        QSettings(QStringLiteral("IndieMesh"), QStringLiteral("IndieMesh")).setValue(QStringLiteral("window"), saveGeometry());
        hide();
        event->ignore();
        return;
    }
    QSettings(QStringLiteral("IndieMesh"), QStringLiteral("IndieMesh")).setValue(QStringLiteral("window"), saveGeometry());
    event->accept();
    QApplication::quit();
}

void MainWindow::changeEvent(QEvent *event) {
    QMainWindow::changeEvent(event);
    if (event->type() == QEvent::WindowStateChange && isMinimized() && hidesToTray()) {
        QTimer::singleShot(0, this, [this] { hide(); });
    }
}

void MainWindow::toggleBackground(bool on) {
    // A login entry for this user and the tray icon: no administrator rights.
    // The service of the node program stays for servers (doc/IM-Clients.md).
    if (!background::setAutostart(on)) {
        background_->setChecked(!on);
        QMessageBox::warning(this, QStringLiteral("IndieMesh"), strings_.get(QStringLiteral("simple.settings.background.failed")));
        return;
    }
    if (tray_) tray_->setVisible(on);
}

void MainWindow::restoreAccount() {
    QString code = restoreCode_->text().trimmed();
    if (code.startsWith(QStringLiteral("indiemesh-backup:"))) code += QLatin1Char(' ') + restorePassword_->text();
    // First press: say which address the code opens. The second press with the same code restores.
    if (restorePreviewed_ != code) {
        QProcess q;
        q.start(nodeProgram(), {QStringLiteral("--data-dir"), client_.dataDir(), QStringLiteral("restore-address"), code});
        if (!q.waitForFinished(10000) || q.exitCode() != 0) {
            restoreError_->setText(strings_.get(QStringLiteral("simple.restore.wrong")));
            return;
        }
        const QString address = QString::fromUtf8(q.readAllStandardOutput()).trimmed();
        restoreError_->setText(strings_.get(QStringLiteral("simple.restore.preview")).replace(QStringLiteral("{address}"), address));
        restorePreviewed_ = code;
        return;
    }
    restorePreviewed_.clear();
    // The node belongs to the old account: stop ours, restore, start again.
    if (ownNode_ && client_.running()) {
        client_.quit();
        node_.waitForFinished(3000);
    } else if (client_.running()) {
        restoreError_->setText(strings_.get(QStringLiteral("simple.error.retry")));
        return;
    }
    QProcess p;
    p.start(nodeProgram(), {QStringLiteral("--data-dir"), client_.dataDir(), QStringLiteral("restore"), code});
    const bool ok = p.waitForFinished(10000) && p.exitCode() == 0;
    if (!ensureNode()) {
        restoreError_->setText(strings_.get(QStringLiteral("simple.error.no_node")));
        return;
    }
    if (!ok) {
        restoreError_->setText(strings_.get(QStringLiteral("simple.restore.wrong")));
        return;
    }
    restoreCode_->clear();
    restorePassword_->clear();
    showPage(HomePage);
    refresh();
    notify({true, QStringLiteral("simple.restore.done"), {}});
}

QStringList MainWindow::missingTexts() {
    QStringList missing;
    for (int i = 0; i < stack_->count(); ++i) {
        const auto labels = stack_->widget(i)->findChildren<QLabel *>();
        for (QLabel *l : labels)
            if (l->text().startsWith(QLatin1String("simple."))) missing << l->text();
        const auto buttons = stack_->widget(i)->findChildren<QAbstractButton *>();
        for (QAbstractButton *b : buttons)
            if (b->text().startsWith(QLatin1String("simple.")) || b->text().isEmpty()) missing << QStringLiteral("button without text on page %1").arg(i);
        const auto edits = stack_->widget(i)->findChildren<QLineEdit *>();
        for (QLineEdit *e : edits)
            if (e->placeholderText().isEmpty() || e->placeholderText().startsWith(QLatin1String("simple.")))
                missing << QStringLiteral("line edit without placeholder on page %1").arg(i);
    }
    return missing;
}

QWidget *MainWindow::buildOffers() {
    offersTitle_ = label(true);
    offersIntro_ = label();
    relay_ = new SwitchButton;
    relayHint_ = label();
    internet_ = new SwitchButton;
    internetHint_ = label();
    programsTitle_ = label();
    programsHint_ = label();
    offersNote_ = label();
    programsRows_ = new QWidget;
    auto *rows = new QVBoxLayout(programsRows_);
    rows->setContentsMargins(0, 0, 0, 0);
    offersBack_ = new QPushButton;
    connect(relay_, &QAbstractButton::clicked, this, [this](bool on) { client_.setRelay(on); });
    connect(internet_, &QAbstractButton::clicked, this, [this](bool on) {
        QString a;
        if (client_.request({QStringLiteral("gateway-offer-set"), on ? QStringLiteral("1") : QStringLiteral("0")}, &a)) notify(ControlClient::parseNote(a));
        refreshOffers();
    });
    connect(offersBack_, &QPushButton::clicked, this, [this] { showPage(SettingsPage); });
    proxy_ = new SwitchButton;
    proxyHint_ = label();
    proxyHint_->setProperty("muted", true);
    connect(proxy_, &QAbstractButton::clicked, this, [this](bool on) {
        QString a;
        const bool ok = client_.request({QStringLiteral("socks-set"), on ? QStringLiteral("1080") : QStringLiteral("0")}, &a);
        const Note note = ok ? ControlClient::parseNote(a) : Note{false, QStringLiteral("simple.error.retry"), {}};
        if (!note.ok) {
            proxy_->setChecked(!on);
            notify(note);
        }
    });
    proxyTile_ = new QWidget;
    auto *proxyLayout = new QVBoxLayout(proxyTile_);
    proxyLayout->setContentsMargins(0, 0, 0, 0);
    proxyLayout->addWidget(proxy_);
    proxyLayout->addWidget(proxyHint_);
    internetTile_ = new QWidget;
    auto *internetLayout = new QVBoxLayout(internetTile_);
    internetLayout->setContentsMargins(0, 0, 0, 0);
    internetLayout->addWidget(internet_);
    internetLayout->addWidget(internetHint_);
    programsTile_ = new QWidget;
    auto *programsLayout = new QVBoxLayout(programsTile_);
    programsLayout->setContentsMargins(0, 0, 0, 0);
    programsLayout->addWidget(programsTitle_);
    programsLayout->addWidget(programsHint_);
    programsLayout->addWidget(programsRows_);
    return column({offersBack_, offersTitle_, offersIntro_, tile({relay_, relayHint_}), tile({internetTile_}), tile({proxyTile_}), tile({programsTile_}), offersNote_});
}

// What this device can offer is asked each time the page opens; a phone offers only to relay.
void MainWindow::refreshOffers() {
    relay_->setChecked(last_.relay);
    bool can = false;
    QString answer;
    if (client_.request({QStringLiteral("gateway-offer")}, &answer)) {
        for (const QString &line : answer.split(QLatin1Char('\n'))) {
            const QStringList f = line.split(QLatin1Char('\t'));
            if (f.size() >= 3 && f.at(0) == QLatin1String("gateway-offer")) {
                internet_->setChecked(f.at(1) == QLatin1String("1"));
                can = f.at(2) == QLatin1String("1");
            }
        }
    }
    internetTile_->setVisible(can);
    proxyTile_->setVisible(can);
    if (can && client_.request({QStringLiteral("socks")}, &answer)) {
        for (const QString &line : answer.split(QLatin1Char('\n'))) {
            const QStringList f = line.split(QLatin1Char('\t'));
            if (f.size() >= 2 && f.at(0) == QLatin1String("socks")) proxy_->setChecked(f.at(1) != QLatin1String("0"));
        }
    }
    programsTile_->setVisible(can);
    offersNote_->setVisible(!can);
    auto *rows = programsRows_->layout();
    while (QLayoutItem *item = rows->takeAt(0)) {
        delete item->widget();
        delete item;
    }
    if (!can || !client_.request({QStringLiteral("services")}, &answer)) return;
    int count = 0;
    for (const QString &line : answer.split(QLatin1Char('\n'))) {
        const QStringList f = line.split(QLatin1Char('\t'));
        if (f.size() < 7 || f.at(0) != QLatin1String("service")) continue;
        ++count;
        const QString who = strings_.get(f.at(5) == QLatin1String("1") ? QStringLiteral("simple.offers.everyone") : QStringLiteral("simple.offers.contacts"));
        auto *row = new SwitchButton;
        row->setText(QStringLiteral("%1 (%2)").arg(svcUnescape(f.at(2)), who));
        row->setChecked(f.at(6) == QLatin1String("1"));
        const QString mesh = f.at(1);
        connect(row, &QAbstractButton::clicked, this, [this, mesh](bool on) {
            QString a;
            client_.request({QStringLiteral("service-enable"), mesh, on ? QStringLiteral("1") : QStringLiteral("0")}, &a);
        });
        rows->addWidget(row);
    }
    if (count == 0) {
        auto *none = label();
        none->setText(strings_.get(QStringLiteral("simple.offers.none")));
        none->setProperty("muted", true);
        rows->addWidget(none);
    }
}

// The service list is rebuilt only when it changed, so a selection and a half typed form survive the refresh.
void MainWindow::refreshServices() {
    QString answer;
    if (!client_.request({QStringLiteral("services")}, &answer) || answer == svcSnapshot_) return;
    svcSnapshot_ = answer;
    const QString keep = svcEditing_;
    svcList_->clear();
    for (const QString &line : answer.split(QLatin1Char('\n'))) {
        const QStringList f = line.split(QLatin1Char('\t'));
        if (f.size() < 7 || f.at(0) != QLatin1String("service")) continue;
        const bool on = f.at(6) == QLatin1String("1");
        auto *item = new QListWidgetItem(QStringLiteral("%1  %2:%3  %4  [%5]  %6").arg(svcUnescape(f.at(2)), f.at(3), f.at(4), f.at(1), strings_.get(f.at(5) == QLatin1String("1") ? QStringLiteral("expert.svc.everyone") : QStringLiteral("expert.svc.contacts")), on ? QStringLiteral("on") : QStringLiteral("off")), svcList_);
        item->setData(Qt::UserRole, f);
        if (f.at(1) == keep) svcList_->setCurrentItem(item);
    }
}
