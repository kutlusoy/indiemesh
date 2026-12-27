#pragma once

#include <QAbstractButton>
#include <QFontMetrics>
#include <QPainter>

// A switch (not a check box): the text on the left, a sliding knob on the right.
class SwitchButton : public QAbstractButton {
public:
    explicit SwitchButton(QWidget *parent = nullptr) : QAbstractButton(parent) {
        setCheckable(true);
        setCursor(Qt::PointingHandCursor);
        QSizePolicy policy(QSizePolicy::Expanding, QSizePolicy::Minimum);
        policy.setHeightForWidth(true);
        setSizePolicy(policy);
    }

    bool hasHeightForWidth() const override { return true; }
    int heightForWidth(int width) const override { return qMax(kTrackH, textBox(width).height()) + 8; }
    QSize sizeHint() const override { return {320, heightForWidth(320)}; }
    QSize minimumSizeHint() const override { return {160, heightForWidth(160)}; }

protected:
    void paintEvent(QPaintEvent *) override {
        QPainter p(this);
        p.setRenderHint(QPainter::Antialiasing);
        const bool night = palette().window().color().lightness() < 128;
        const QColor on = night ? QColor("#f1f1f2") : QColor("#444444");
        const QColor off = night ? QColor("#34373d") : QColor("#c9cacf");
        const QColor knob = isChecked() ? (night ? QColor("#131416") : QColor("#ffffff"))
                                        : (night ? QColor("#9b9fa7") : QColor("#ffffff"));
        const int textWidth = qMax(40, width() - kTrackW - kGap);
        p.setPen(isEnabled() ? palette().windowText().color() : palette().color(QPalette::Disabled, QPalette::WindowText));
        p.drawText(QRect(0, 0, textWidth, height()), Qt::AlignVCenter | Qt::AlignLeft | Qt::TextWordWrap, text());
        const QRect track(width() - kTrackW, (height() - kTrackH) / 2, kTrackW, kTrackH);
        p.setPen(Qt::NoPen);
        p.setBrush(isChecked() ? on : off);
        p.drawRoundedRect(track, kTrackH / 2.0, kTrackH / 2.0);
        const int d = kTrackH - 6;
        const int x = isChecked() ? track.right() - 3 - d + 1 : track.left() + 3;
        p.setBrush(knob);
        p.drawEllipse(QRect(x, track.top() + 3, d, d));
        if (hasFocus()) {
            p.setBrush(Qt::NoBrush);
            p.setPen(QPen(palette().highlight().color(), 1));
            p.drawRoundedRect(track.adjusted(-2, -2, 2, 2), kTrackH / 2.0 + 2, kTrackH / 2.0 + 2);
        }
    }

private:
    static constexpr int kTrackW = 44, kTrackH = 24, kGap = 12;
    QRect textBox(int width) const {
        const int textWidth = qMax(40, width - kTrackW - kGap);
        return fontMetrics().boundingRect(0, 0, textWidth, 10000, Qt::TextWordWrap, text());
    }
};
