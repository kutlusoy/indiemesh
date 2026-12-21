package com.kutlusoy.indiemesh;

final class PathSnapshot {
    static final int CAPACITY = 4;

    private PathSnapshot() {}

    static boolean contains(long[] ids, long id) {
        for (long value : ids) if (value == id) return true;
        return false;
    }

    static boolean valid(long[] live, int count, long[] owned) {
        if (live.length != CAPACITY || count < 0 || count > CAPACITY
                || owned.length > CAPACITY) return false;
        int seen = 0;
        for (int i = 0; i < live.length; i++) {
            long id = live[i];
            if (id == -1) continue;
            if (id < 0 || !contains(owned, id)) return false;
            for (int j = 0; j < i; j++) if (live[j] == id) return false;
            seen++;
        }
        return count == seen;
    }
}
