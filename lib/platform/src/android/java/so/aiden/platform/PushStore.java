package ca.rbc.aidenstudio.platform;

import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.DataInputStream;
import java.io.DataOutputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.StandardCopyOption;
import java.util.Arrays;
import java.util.LinkedHashMap;
import java.util.Map;

/**
 * What the messaging service needs when the system starts the process only for a
 * pushed message, with no activity and no native code in it: each grant's key and
 * the name of its host (the app replaces them, Host::set_push_keys), and the seq of
 * the last payload shown per grant and notification id (the service records it).
 *
 * Two files in one private directory, each replaced whole by a rename, so a reader
 * never sees half of one. The app and the service write from different threads of
 * one process, hence the lock.
 *
 * Nothing here needs Android: tools/android/test-push.sh runs it on the host JVM.
 */
final class PushStore {
    /** The length of a grant's key. */
    static final int KEY_BYTES = 32;
    /**
     * How many notification ids a grant's seqs are kept for. A host numbers its
     * panes without end, so the ids it pushes for keep coming: past this many, the
     * one shown longest ago is forgotten and its seq becomes the grant's floor,
     * which an id not remembered must exceed. A host's seq grows across all its
     * ids, so the floor turns away only payloads older than this many newer
     * notifications of that host.
     */
    static final int IDS_PER_GRANT = 64;

    private static final String KEYS = "keys";
    private static final String SHOWN = "shown";
    // The first int of each file. A file of another version reads as none.
    private static final int KEYS_VERSION = 1;
    private static final int SHOWN_VERSION = 2;
    private static final Object LOCK = new Object();

    /** A grant's key and the host it belongs to. */
    static final class Key {
        final byte[] key;
        final String host;

        Key(byte[] key, String host) {
            this.key = key;
            this.host = host;
        }
    }

    /** What one grant showed. */
    private static final class Shown {
        // The highest seq among the ids forgotten; below every seq while there is none.
        long floor = Long.MIN_VALUE;
        // The seq last shown per notification id.
        final Map<String, Long> ids = new LinkedHashMap<>();
    }

    private final File dir;

    /** The store in {@code dir}, created by the first write. */
    PushStore(File dir) {
        this.dir = dir;
    }

    /**
     * Replaces every key: grant i opens with the KEY_BYTES of {@code keys} starting
     * at KEY_BYTES * i and belongs to {@code hosts[i]}. What was shown for a grant
     * no longer named is forgotten with it.
     */
    void setKeys(String[] grants, byte[] keys, String[] hosts) throws IOException {
        synchronized (LOCK) {
            ByteArrayOutputStream bytes = new ByteArrayOutputStream();
            DataOutputStream out = new DataOutputStream(bytes);
            out.writeInt(KEYS_VERSION);
            out.writeInt(grants.length);
            for (int i = 0; i < grants.length; i++) {
                out.writeUTF(grants[i]);
                out.write(keys, i * KEY_BYTES, KEY_BYTES);
                out.writeUTF(hosts[i]);
            }
            replace(KEYS, bytes.toByteArray());

            Map<String, Shown> shown = shown();
            if (shown.keySet().retainAll(Arrays.asList(grants))) {
                save(shown);
            }
        }
    }

    /** The key of {@code grant}; null when the app named none for it. */
    Key key(String grant) {
        synchronized (LOCK) {
            try {
                DataInputStream in = open(KEYS, KEYS_VERSION);
                for (int left = in.readInt(); left > 0; left--) {
                    String name = in.readUTF();
                    byte[] key = new byte[KEY_BYTES];
                    in.readFully(key);
                    String host = in.readUTF();
                    if (name.equals(grant)) {
                        return new Key(key, host);
                    }
                }
            } catch (IOException unreadable) {
                // No file yet, or not one this version wrote: no keys.
            }
            return null;
        }
    }

    /**
     * Whether the payload numbered {@code seq} for notification {@code id} of
     * {@code grant} is newer than the last one shown for them, which it then
     * becomes. A delivery repeated or overtaken by a later one is not, nor is one
     * at or below the grant's floor for an id no longer remembered.
     *
     * @throws IOException when it is newer and that cannot be recorded
     */
    boolean advance(String grant, String id, long seq) throws IOException {
        synchronized (LOCK) {
            Map<String, Shown> shown = shown();
            Shown entry = shown.get(grant);
            if (entry == null) {
                entry = new Shown();
                shown.put(grant, entry);
            }
            Long last = entry.ids.get(id);
            if (seq <= (last != null ? last : entry.floor)) {
                return false;
            }
            entry.ids.put(id, seq);
            if (entry.ids.size() > IDS_PER_GRANT) {
                // A grant's seq only grows: the lowest is the one shown longest ago.
                String oldest = id;
                for (Map.Entry<String, Long> other : entry.ids.entrySet()) {
                    if (other.getValue() < entry.ids.get(oldest)) {
                        oldest = other.getKey();
                    }
                }
                entry.floor = Math.max(entry.floor, entry.ids.remove(oldest));
            }
            save(shown);
            return true;
        }
    }

    /** What each grant showed; empty when the file does not read. */
    private Map<String, Shown> shown() {
        Map<String, Shown> shown = new LinkedHashMap<>();
        try {
            DataInputStream in = open(SHOWN, SHOWN_VERSION);
            for (int grants = in.readInt(); grants > 0; grants--) {
                String grant = in.readUTF();
                Shown entry = new Shown();
                entry.floor = in.readLong();
                for (int left = in.readInt(); left > 0; left--) {
                    String id = in.readUTF();
                    entry.ids.put(id, in.readLong());
                }
                shown.put(grant, entry);
            }
        } catch (IOException unreadable) {
            shown.clear();
        }
        return shown;
    }

    private void save(Map<String, Shown> shown) throws IOException {
        ByteArrayOutputStream bytes = new ByteArrayOutputStream();
        DataOutputStream out = new DataOutputStream(bytes);
        out.writeInt(SHOWN_VERSION);
        out.writeInt(shown.size());
        for (Map.Entry<String, Shown> grant : shown.entrySet()) {
            out.writeUTF(grant.getKey());
            out.writeLong(grant.getValue().floor);
            out.writeInt(grant.getValue().ids.size());
            for (Map.Entry<String, Long> id : grant.getValue().ids.entrySet()) {
                out.writeUTF(id.getKey());
                out.writeLong(id.getValue());
            }
        }
        replace(SHOWN, bytes.toByteArray());
    }

    /** The file {@code name} past its version, which must be {@code version}. */
    private DataInputStream open(String name, int version) throws IOException {
        byte[] content = Files.readAllBytes(new File(dir, name).toPath());
        DataInputStream in = new DataInputStream(new ByteArrayInputStream(content));
        if (in.readInt() != version) {
            throw new IOException(name + " has an unknown version");
        }
        return in;
    }

    /** Puts {@code content} in the file {@code name}, whole or not at all. */
    private void replace(String name, byte[] content) throws IOException {
        if (!dir.isDirectory() && !dir.mkdirs()) {
            throw new IOException("cannot create " + dir);
        }
        File fresh = new File(dir, name + ".new");
        try (FileOutputStream out = new FileOutputStream(fresh)) {
            out.write(content);
            out.getFD().sync();
        }
        Files.move(fresh.toPath(), new File(dir, name).toPath(),
                StandardCopyOption.ATOMIC_MOVE);
    }
}
