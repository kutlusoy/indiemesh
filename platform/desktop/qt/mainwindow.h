#pragma once
#include <QMainWindow>
#include "switchbutton.h"
#include <QMap>
#include <QSet>
#include <QProcess>
#include <QTimer>
class QNetworkAccessManager;

#include "controlclient.h"
#include "strings.h"

class ChatWindow;
class QCheckBox;
class QComboBox;
class QLabel;
class QLineEdit;
class QListWidget;
class QPlainTextEdit;
class QPushButton;
class QStackedWidget;
class QSystemTrayIcon;

class MainWindow : public QMainWindow {
    Q_OBJECT
public:
    enum Page { Welcome, HomePage, AddPage, ContactPage, BackupPage, RestorePage, SettingsPage, RoomsPage, OffersPage, LinksPage };

    MainWindow(const QString &dataDir, const QString &lang);
    ~MainWindow() override;

    // Starts a node for this session unless one already runs.
    bool ensureNode();
    void setLanguage(const QString &lang);
    void showPage(Page page);
    // The two places of Home: 0 chats, 1 me.
    void selectTab(int index);
    void openChat(const QString &address, const QString &name);
    void applyTheme();
    void openRoom(const QString &id, const QString &name);
    Page current() const;
    // Texts that still show a raw catalogue key (for the self test).
    QStringList missingTexts();
    QWidget *pageWidget(Page page) const;
    // True when the window can go to the tray (the person switched it on and a tray exists).
    bool hidesToTray() const;
    void setupTray();

protected:
    void closeEvent(QCloseEvent *event) override;
    void changeEvent(QEvent *event) override;

private slots:
    void refresh();
    void showCode();

private:
    QString contactState(const Contact &c) const;
    QWidget *buildWelcome();
    QWidget *buildHome();
    QWidget *buildAdd();
    QWidget *buildContact();
    QWidget *buildBackup();
    QWidget *buildRestore();
    QWidget *buildSettings();
    QWidget *buildRooms();
    QWidget *buildLinks();
    void refreshLinks();
    QWidget *buildOffers();
    void refreshRooms();
    void applyTexts();
    void notify(const Note &note);
    void showError(QLabel *label, const Note &note);
    void openContact(int row);
    void fillContacts();
    static QString shortName(const QString &name, const QString &address);
    bool favourite(const QString &address) const;
    void toggleBackground(bool on);
    void restoreAccount();
    QString nodeProgram() const;

    ControlClient client_;
    Strings strings_;
    QStackedWidget *stack_ = nullptr;
    QProcess node_;
    bool ownNode_ = false;
    QSystemTrayIcon *tray_ = nullptr;
    QAction *trayOpen_ = nullptr;
    QAction *trayQuit_ = nullptr;
    QTimer timer_;
    Home last_;
    int selected_ = -1;
    QMap<QString, ChatWindow *> chats_;
    QMap<QString, ChatWindow *> roomWindows_;

    QLabel *welcomeTitle_, *welcomeBody_, *status_, *addressLabel_, *addressValue_, *backupBanner_, *qr_;
    QStackedWidget *tabs_ = nullptr;
    QPushButton *navChats_ = nullptr, *navPeople_ = nullptr, *navMe_ = nullptr;
    bool pairing_ = false;
    QPushButton *pair_ = nullptr;
    QLabel *pairHint_ = nullptr;
    QPushButton *roomsButton_, *start_, *restoreLink_, *copy_, *add_, *settings_, *backupNow_;
    QLabel *contactsTitle_;
    QListWidget *list_;
    QLineEdit *search_;
    QVector<int> rows_;
    QPushButton *contactFavourite_, *contactMore_;
    QWidget *contactMorePanel_;
    SwitchButton *capRelay_, *capInternet_;
    QLabel *capTitle_, *capHint_, *capRelayHint_, *capInternetHint_;
    QListWidget *convs_;
    QLineEdit *addAddress_, *addName_, *addMessage_, *restoreCode_;
    QWidget *expertTile_ = nullptr;
    QLabel *statNames_[4], *statValues_[4];
    QWidget *requestsBox_ = nullptr;
    QString requestsSignature_;
    QLabel *addError_, *addIpHint_, *restoreTitle_, *restoreError_;
    QPushButton *addConfirm_, *addBack_, *restoreConfirm_, *restoreBack_;
    QLabel *contactName_, *contactShort_, *contactAddress_, *contactState_, *populationTitle_;
    QListWidget *populationList_;
    QWidget *populationTile_;
    QLineEdit *nickEdit_;
    QPushButton *contactRename_, *contactChat_, *contactBlock_, *contactRemove_, *contactBack_, *nickSave_;
    QLabel *nickLabel_, *nickHint_;
    QLabel *backupTitle_, *backupBody_;
    QPlainTextEdit *backupCode_;
    QLabel *backupFileHint_;
    QLineEdit *backupPassword_, *restorePassword_;
    QPushButton *backupFile_, *restoreFile_, *sharesButton_;
    QLineEdit *sharesNeeded_, *sharesTotal_, *limitsEdit_, *connectEdit_;
    QLabel *limitsInfo_;
    QPushButton *limitsSave_, *limitsReset_, *connectButton_;
    QWidget *linksBox_;
    QString linksSig_;
    void fillLinks();
    QPushButton *backupCopy_, *backupDone_, *backupLater_;
    QLabel *settingsTitle_, *versionLabel_, *expertInfo_;
    QPushButton *settingsBackup_, *dynSave_, *pubSave_;
    QLabel *pubTitle_, *pubHint_, *pubState_;
    QLineEdit *pubWhere_;
    QLabel *updTitle_, *updHint_, *updState_;
    SwitchButton *updAuto_;
    QLabel *logTitle_;
    QPlainTextEdit *logView_;
    QPushButton *updFetch_, *updInstall_;
    QLabel *ownTitle_, *ownHint_, *ownState_;
    QLineEdit *ownSecret_, *ownFile_;
    QComboBox *ownChip_, *ownBoard_, *ownVersion_;
    QLabel *ownChipCap_, *ownBoardCap_, *ownVersionCap_;
    bool ownMaking_ = false;
    // What was shown and has to be confirmed by pressing the button again.
    QString ownReplace_, restorePreviewed_;
    QPushButton *ownChoose_, *ownGenerate_, *ownImport_, *ownReveal_, *ownAuthorize_;
    bool updBusy_ = false;
    QLabel *dynTitle_, *dynHint_, *dynResult_;
    QLineEdit *dynUrl_;
    QNetworkAccessManager *dynNet_ = nullptr;
    QTimer dynTimer_;
    qint64 dynAt_ = 0;
    bool dynOk_ = false;
    void updateDynDns();
    void showDynResult();
    QLabel *relayHint_, *backgroundHint_, *expertHint_, *myName_, *nobody_, *roomHoursHint_;
    SwitchButton *bridge_, *background_;
    SwitchButton *relay_, *internet_, *proxy_;
    QLabel *proxyHint_;
    QWidget *proxyTile_;
    QLabel *offersTitle_, *offersIntro_, *internetHint_, *programsTitle_, *programsHint_, *offersNote_;
    QWidget *internetTile_, *programsTile_, *programsRows_;
    QPushButton *offersButton_, *offersBack_;
    void refreshOffers();
    QPushButton *expert_;
    bool expertOn_ = false;
    QWidget *svcPanel_;
    QLabel *svcTitle_, *svcHint_;
    QListWidget *svcList_;
    QLineEdit *svcName_, *svcHost_, *svcPort_, *svcMesh_;
    QComboBox *svcAccess_;
    QPushButton *svcSave_, *svcToggle_, *svcRemove_, *svcNew_, *socksSave_;
    QLabel *socksTitle_, *socksHint_;
    QLineEdit *socksPort_;
    QString svcEditing_, svcSnapshot_;
    void refreshServices();
    QLabel *nearbyTitle_, *addTitle_;
    QListWidget *nearbyList_;
    QPushButton *settingsBack_;
    QLabel *languageLabel_;
    QLabel *themeLabel_;
    QLabel *styleLabel_;
    QComboBox *style_;
    QComboBox *theme_;
    QComboBox *language_;
    QLabel *linksTitle_, *linksReach_;
    QListWidget *linksList_;
    QPushButton *linksButton_, *linksBack_;
    QLabel *roomsTitle_, *roomsNewTitle_, *roomsJoinTitle_, *roomInfo_;
    QListWidget *roomsList_;
    QLineEdit *roomName_, *roomHours_, *roomInvite_;
    QPushButton *roomCreate_, *roomJoin_, *roomsBack_, *roomsOpen_;
};
