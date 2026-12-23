#pragma once
#include <QHash>
#include <QString>
#include <QStringList>
#include <QVariantMap>

// The catalogue of i18n/*.json (shared with every other platform).
class Strings {
public:
    explicit Strings(const QString &lang);
    // Text for a key; English if the language lacks it; the key itself if
    // nobody has it, so a missing text is visible.
    QString get(const QString &key) const;
    // Same with {name} placeholders replaced.
    QString format(const QString &key, const QVariantMap &args) const;
    QString lang() const { return lang_; }
    static QStringList languages();
    static QString systemLanguage();

private:
    QString lang_;
    QHash<QString, QString> table_;
    QHash<QString, QString> fallback_;
};
