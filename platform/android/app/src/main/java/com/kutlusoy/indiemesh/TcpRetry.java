package com.kutlusoy.indiemesh;

final class TcpRetry {
    static final int MAX_ATTEMPTS = 3;
    private static final long INITIAL_MS = 1000;
    private int attempts;
    private long nextAt = -1;

    void disconnected(long now) {
        if (nextAt < 0 && attempts < MAX_ATTEMPTS) {
            nextAt = now + (INITIAL_MS << attempts);
        }
    }

    boolean due(long now) {
        return nextAt >= 0 && now >= nextAt && attempts < MAX_ATTEMPTS;
    }

    boolean take(long now) {
        if (!due(now)) return false;
        attempts++;
        nextAt = -1;
        return true;
    }

    void reset() {
        attempts = 0;
        nextAt = -1;
    }

    void connected() {
        nextAt = -1;
    }

    boolean exhausted() {
        return attempts >= MAX_ATTEMPTS;
    }

    int attempts() {
        return attempts;
    }
}
