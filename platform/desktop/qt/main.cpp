#include <QApplication>
#include <QDir>
#include <QSettings>
#include <QPixmap>
#include <QTextStream>
#include <QThread>

#include "background.h"
#include "mainwindow.h"

namespace {
const char *pageName(MainWindow::Page page) {
    switch (page) {
    case MainWindow::Welcome: return "welcome";
    case MainWindow::HomePage: return "home";
    case MainWindow::AddPage: return "add";
    case MainWindow::ContactPage: return "contact";
    case MainWindow::BackupPage: return "backup";
    case MainWindow::RestorePage: return "restore";
    case MainWindow::SettingsPage: return "settings";
    case MainWindow::RoomsPage: return "rooms";
    case MainWindow::OffersPage: return "offers";
    case MainWindow::LinksPage: return "links";
    }
    return "page";
}

// Draws every page in both languages (also the self test: no text may show
// a raw catalogue key).
int walk(MainWindow &w, const QString &shots) {
    int failures = 0;
    for (const QString &lang : {QStringLiteral("en"), QStringLiteral("de")}) {
        w.setLanguage(lang);
        for (int p = MainWindow::Welcome; p <= MainWindow::LinksPage; ++p) {
            const auto page = static_cast<MainWindow::Page>(p);
            w.showPage(page);
            w.setLanguage(lang);
            w.showPage(page);
            QApplication::processEvents();
            const QStringList missing = w.missingTexts();
            for (const QString &m : missing) {
                QTextStream(stderr) << lang << " " << pageName(page) << ": " << m << "\n";
                ++failures;
            }
            if (!shots.isEmpty()) {
                QDir().mkpath(shots);
                w.grab().save(QDir(shots).filePath(QStringLiteral("%1-%2.png").arg(lang, QString::fromLatin1(pageName(page)))));
                if (page == MainWindow::HomePage) {
                    w.selectTab(1);
                    QApplication::processEvents();
                    w.grab().save(QDir(shots).filePath(QStringLiteral("%1-home-me.png").arg(lang)));
                    w.selectTab(0);
                }
            }
        }
    }
    return failures;
}
}  // namespace

int main(int argc, char **argv) {
    QApplication app(argc, argv);
    app.setApplicationName(QStringLiteral("IndieMesh"));
    app.setApplicationVersion(QStringLiteral(INDIEMESH_VERSION));
    const QStringList args = app.arguments();
    if (args.contains(QStringLiteral("--version"))) {
        QTextStream(stdout) << "indiemesh-gui " << INDIEMESH_VERSION << "\n";
        return 0;
    }
    QString lang = Strings::systemLanguage();
    const QString chosen = QSettings(QStringLiteral("IndieMesh"), QStringLiteral("IndieMesh")).value(QStringLiteral("lang")).toString();
    if (Strings::languages().contains(chosen)) lang = chosen;
    const int l = args.indexOf(QStringLiteral("--lang"));
    if (l >= 0 && l + 1 < args.size()) lang = args.at(l + 1);

    app.setWindowIcon(background::icon(app.palette().window().color().lightness() < 128));
    MainWindow window(ControlClient::defaultDataDir(), lang);
    if (!window.ensureNode()) {
        QTextStream(stderr) << "indiemesh-gui: no node could be started\n";
        return 1;
    }
    if (args.contains(QStringLiteral("--selftest"))) return walk(window, QString()) == 0 ? 0 : 1;
    const int s = args.indexOf(QStringLiteral("--screenshots"));
    if (s >= 0 && s + 1 < args.size()) {
        window.show();
        return walk(window, args.at(s + 1)) == 0 ? 0 : 1;
    }
    window.showPage(MainWindow::HomePage);
    // Started at login: only the tray icon, unless there is no tray.
    if (!(args.contains(QStringLiteral("--background")) && window.hidesToTray())) window.show();
    return app.exec();
}
