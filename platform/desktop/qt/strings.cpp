#include "strings.h"

#include <QFile>
#include <QJsonDocument>
#include <QJsonObject>
#include <QLocale>

static QHash<QString, QString> load(const QString &lang) {
    QHash<QString, QString> out;
    QFile file(QStringLiteral(":/i18n/%1.json").arg(lang));
    if (!file.open(QIODevice::ReadOnly)) return out;
    const QJsonObject object = QJsonDocument::fromJson(file.readAll()).object();
    for (auto it = object.begin(); it != object.end(); ++it) out.insert(it.key(), it.value().toString());
    return out;
}

Strings::Strings(const QString &lang)
    : lang_(languages().contains(lang) ? lang : QStringLiteral("en")),
      table_(load(lang_)),
      fallback_(load(QStringLiteral("en"))) {}

QString Strings::get(const QString &key) const {
    if (table_.contains(key)) return table_.value(key);
    if (fallback_.contains(key)) return fallback_.value(key);
    return key;
}

QString Strings::format(const QString &key, const QVariantMap &args) const {
    QString text = get(key);
    for (auto it = args.begin(); it != args.end(); ++it)
        text.replace(QStringLiteral("{%1}").arg(it.key()), it.value().toString());
    return text;
}

QStringList Strings::languages() {
    return {QStringLiteral("en"), QStringLiteral("de"), QStringLiteral("es"), QStringLiteral("fr"),
            QStringLiteral("it"), QStringLiteral("tr"), QStringLiteral("ru"), QStringLiteral("pt"),
            QStringLiteral("pl"), QStringLiteral("nl"), QStringLiteral("zh"), QStringLiteral("ja")};
}

QString Strings::systemLanguage() {
    const QString code = QLocale::system().name().section(QLatin1Char('_'), 0, 0);
    return languages().contains(code) ? code : QStringLiteral("en");
}
