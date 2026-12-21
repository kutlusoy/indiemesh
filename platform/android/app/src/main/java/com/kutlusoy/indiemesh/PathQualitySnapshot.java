package com.kutlusoy.indiemesh;

final class PathQualitySnapshot {
    static final int FIELDS = 10;
    static final int LENGTH = PathSnapshot.CAPACITY * FIELDS;

    private PathQualitySnapshot() {}

    static boolean valid(long[] values, int count, long[] owned) {
        if (values.length != LENGTH) return false;
        long[] ids = new long[PathSnapshot.CAPACITY];
        for (int i = 0; i < ids.length; i++) {
            int offset = i * FIELDS;
            long id = values[offset];
            ids[i] = id;
            for (int j = 1; j < FIELDS; j++) {
                long value = values[offset + j];
                if (id == -1 ? value != -1 : value < (j == 9 ? -1 : 0)) return false;
            }
        }
        return PathSnapshot.valid(ids, count, owned);
    }

    static String describe(long[] values, long id) {
        for (int offset = 0; offset < LENGTH; offset += FIELDS) {
            if (values[offset] != id) continue;
            long estimate = values[offset + 9];
            return "Handshake: " + values[offset + 1] + " µs"
                    + "\nSent: " + values[offset + 2] + " records / " + values[offset + 4] + " B"
                    + "\nReceived: " + values[offset + 3] + " records / " + values[offset + 5] + " B"
                    + "\nSend/receive errors: " + values[offset + 6] + "/" + values[offset + 7]
                    + "; idle timeouts: " + values[offset + 8]
                    + "\nLocal write: " + (estimate < 0 ? "not measured" : estimate + " µs/KiB");
        }
        return "";
    }
}
