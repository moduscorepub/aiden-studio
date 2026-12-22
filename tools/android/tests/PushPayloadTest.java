package ca.rbc.aidenstudio.platform;

import java.io.ByteArrayOutputStream;
import java.io.DataOutputStream;
import java.io.File;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Paths;
import java.security.GeneralSecurityException;
import java.util.Arrays;
import java.util.Base64;
import java.util.regex.Matcher;
import java.util.regex.Pattern;
import javax.crypto.Cipher;
import javax.crypto.spec.GCMParameterSpec;
import javax.crypto.spec.SecretKeySpec;

/**
 * Host checks of what the messaging service decides without Android: that a sealed
 * payload opens only as the grant, id and kind it was sealed for, that a grant
 * pushes only for its own ids, that taking a notification away obeys the same
 * rules as showing one, and that a payload is shown once, in order.
 */
public final class PushPayloadTest {
    private PushPayloadTest() {}

    /**
     * {@code args[0]} is the known answer every implementation of the sealed payload
     * shares (sealed-v1.json), {@code args[1]} an empty directory for the store.
     */
    public static void main(String[] args) throws Exception {
        String vector = new String(Files.readAllBytes(Paths.get(args[0])), StandardCharsets.UTF_8);
        opens(vector);
        ownsOnlyItsGrantsIds(vector);
        clearsOnlySealedAndNewer(vector, new File(args[1], "clear"));
        showsOnceInOrder(new File(args[1], "seqs"));
        keepsAFloorPastTheLimit(new File(args[1], "ids"));
        readsAnOlderLedgerAsEmpty(new File(args[1], "old"));
        replacesKeys(new File(args[1], "keys"));
        System.out.println("Android push payload checks passed");
    }

    private static void opens(String vector) {
        byte[] key = hex(field(vector, "key_hex"));
        String grant = field(vector, "grant");
        String id = field(vector, "id");
        String kind = field(vector, "kind");
        String sealed = field(vector, "sealed");

        check(field(vector, "plaintext").equals(PushPayload.open(key, grant, id, kind, sealed)),
                "the known answer does not open to its plaintext");
        check(PushPayload.open(key, grant, id, field(vector, "tampered_kind"), sealed) == null,
                "a payload opened as another kind");
        check(PushPayload.open(key, grant + "x", id, kind, sealed) == null,
                "a payload opened for another grant");
        check(PushPayload.open(key, grant, id + "x", kind, sealed) == null,
                "a payload opened for another id");
        byte[] other = key.clone();
        other[0] ^= 1;
        check(PushPayload.open(other, grant, id, kind, sealed) == null,
                "a payload opened with another key");
        // Four characters are three bytes: the tag loses its end.
        check(PushPayload.open(key, grant, id, kind, sealed.substring(0, sealed.length() - 4))
                == null, "a truncated payload opened");
        // 36 characters are 27 bytes, one short of a nonce and a tag.
        check(PushPayload.open(key, grant, id, kind, sealed.substring(0, 36)) == null,
                "a payload shorter than a nonce and a tag opened");
        check(PushPayload.open(key, grant, id, kind, "") == null, "an empty payload opened");
        check(PushPayload.open(key, grant, id, kind, "not base64url!") == null,
                "a payload that is not base64url opened");
    }

    private static void ownsOnlyItsGrantsIds(String vector) {
        String grant = field(vector, "grant");
        check(PushPayload.owns(grant, field(vector, "id")), "a grant's own id was refused");
        check(PushPayload.owns(grant, grant + ".pane-0"), "pane 0 was refused");
        String[] foreign = {
            // What the app posts itself, and another grant's.
            "pane:12", "other.pane-12", "x" + grant + ".pane-12", grant + "x.pane-12",
            grant, grant + ".pane-", grant + ".pane-x", grant + ".pane-12x", grant + ".pane--1",
            grant + ".pane-12 ", grant + ":pane-12",
            // A digit, but not an ASCII one.
            grant + ".pane-\uff11",
        };
        for (String id : foreign) {
            check(!PushPayload.owns(grant, id), "a grant owned the id " + id);
        }
    }

    private static void clearsOnlySealedAndNewer(String vector, File dir) throws Exception {
        byte[] key = hex(field(vector, "key_hex"));
        byte[] nonce = hex(field(vector, "nonce_hex"));
        String grant = field(vector, "grant");
        String id = field(vector, "id");
        String shown = field(vector, "sealed");
        // The helper seals as the contract says, or what follows proves nothing.
        check(shown.equals(seal(key, nonce, grant, id, field(vector, "kind"),
                field(vector, "plaintext"))), "the test does not seal like the known answer");
        String older = "{\"v\":1,\"seq\":6}";
        String newer = "{\"v\":1,\"seq\":8}";
        String sealedOlder = seal(key, nonce, grant, id, "clear", older);
        String sealedNewer = seal(key, nonce, grant, id, "clear", newer);
        byte[] other = key.clone();
        other[31] ^= 1;

        check(PushPayload.open(key, grant, id, "clear", "") == null, "an unsealed clear opened");
        check(PushPayload.open(key, grant, id, "clear", shown) == null,
                "a notification's payload opened as a clear");
        check(PushPayload.open(key, grant, id, "clear",
                seal(other, nonce, grant, id, "clear", newer)) == null,
                "a clear sealed with another key opened");
        check(PushPayload.open(key, grant, grant + ".pane-13", "clear", sealedNewer) == null,
                "a clear opened for another notification");

        PushStore store = new PushStore(dir);
        check(store.advance(grant, id, 7), "the notification was dropped");
        check(older.equals(PushPayload.open(key, grant, id, "clear", sealedOlder))
                && !store.advance(grant, id, 6), "a clear older than the notification passed");
        check(newer.equals(PushPayload.open(key, grant, id, "clear", sealedNewer))
                && store.advance(grant, id, 8), "a sealed newer clear was dropped");
        check(!store.advance(grant, id, 8), "a repeated clear passed");
    }

    private static void showsOnceInOrder(File dir) throws IOException {
        PushStore store = new PushStore(dir);
        check(store.advance("grant", "pane-1", 7), "the first payload was dropped");
        check(!store.advance("grant", "pane-1", 7), "a repeated payload was shown again");
        check(!store.advance("grant", "pane-1", 6), "an overtaken payload was shown");
        check(store.advance("grant", "pane-1", 8), "a newer payload was dropped");
        check(store.advance("grant", "pane-2", 3), "another id shared pane-1's seq");
        check(store.advance("other", "pane-1", 1), "another grant shared this one's seq");
        // The process the next message starts reads what this one recorded.
        check(!new PushStore(dir).advance("grant", "pane-1", 8), "the seq did not persist");
        check(new PushStore(dir).advance("grant", "pane-1", 9), "the store stopped advancing");
    }

    private static void keepsAFloorPastTheLimit(File dir) throws IOException {
        PushStore store = new PushStore(dir);
        for (int id = 0; id <= PushStore.IDS_PER_GRANT; id++) {
            check(store.advance("grant", "pane-" + id, id + 1), "a new id was dropped");
        }
        check(!store.advance("grant", "pane-" + PushStore.IDS_PER_GRANT,
                PushStore.IDS_PER_GRANT + 1), "the newest id was forgotten");
        check(!store.advance("grant", "pane-1", 2), "an id within the limit was forgotten");
        // pane-0 went, and its seq 1 is the floor.
        check(!store.advance("grant", "pane-0", 1), "a forgotten id's payload was shown again");
        check(!store.advance("grant", "pane-999", 1), "a payload at the floor was shown");
        check(store.advance("other", "pane-0", 1), "another grant shared this one's floor");
        check(store.advance("grant", "pane-0", PushStore.IDS_PER_GRANT + 2),
                "a newer payload for a forgotten id was dropped");
        // That forgot pane-1 with seq 2; the process the next message starts knows.
        check(!new PushStore(dir).advance("grant", "pane-1", 2), "the floor did not persist");
    }

    private static void readsAnOlderLedgerAsEmpty(File dir) throws IOException {
        // The ledger before it kept a floor: version 1, then per grant its ids and
        // seqs. Read as today's, an id this short leaves a floor above every seq.
        ByteArrayOutputStream bytes = new ByteArrayOutputStream();
        DataOutputStream out = new DataOutputStream(bytes);
        out.writeInt(1);
        out.writeInt(1);
        out.writeUTF("grant");
        out.writeInt(1);
        out.writeUTF("p1");
        out.writeLong(5);
        Files.createDirectories(dir.toPath());
        Files.write(new File(dir, "shown").toPath(), bytes.toByteArray());

        PushStore store = new PushStore(dir);
        check(store.advance("grant", "p1", 5), "an older ledger was not read as empty");
        check(!store.advance("grant", "p1", 5), "the ledger did not start over");
    }

    private static void replacesKeys(File dir) throws IOException {
        PushStore store = new PushStore(dir);
        check(store.key("a") == null, "an empty store had a key");
        byte[] keys = new byte[2 * PushStore.KEY_BYTES];
        Arrays.fill(keys, 0, PushStore.KEY_BYTES, (byte) 1);
        Arrays.fill(keys, PushStore.KEY_BYTES, keys.length, (byte) 2);
        store.setKeys(new String[] {"a", "b"}, keys, new String[] {"devbox", "b\u00fcro"});
        PushStore.Key second = new PushStore(dir).key("b");
        check(second != null && second.host.equals("b\u00fcro")
                && Arrays.equals(second.key, Arrays.copyOfRange(keys, PushStore.KEY_BYTES,
                        keys.length)), "the second grant's key did not come back");
        check(store.advance("a", "pane-1", 5) && store.advance("b", "pane-1", 5),
                "a first payload was dropped");

        store.setKeys(new String[] {"b"}, Arrays.copyOfRange(keys, PushStore.KEY_BYTES,
                keys.length), new String[] {"b\u00fcro"});
        check(store.key("a") == null, "a revoked grant kept its key");
        check(store.key("b") != null, "a kept grant lost its key");
        check(store.advance("a", "pane-1", 5), "a revoked grant's seqs were kept");
        check(!store.advance("b", "pane-1", 5), "a kept grant's seqs were forgotten");
    }

    /**
     * The string {@code name} of the flat JSON object {@code json}, in which the
     * only escape is that of a quote.
     */
    private static String field(String json, String name) {
        Matcher match = Pattern.compile("\"" + name + "\"\\s*:\\s*\"((?:[^\"\\\\]|\\\\\")*)\"")
                .matcher(json);
        check(match.find(), "the vector has no " + name);
        return match.group(1).replace("\\\"", "\"");
    }

    /** Seals {@code plaintext} as a host does (the platform repo's apps/push/README.md, "Sealed payloads"). */
    static String seal(byte[] key, byte[] nonce, String grant, String id, String kind,
            String plaintext) throws GeneralSecurityException {
        Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
        cipher.init(Cipher.ENCRYPT_MODE, new SecretKeySpec(key, "AES"),
                new GCMParameterSpec(128, nonce));
        cipher.updateAAD(("aiden-push v1\0" + grant + '\0' + id + '\0' + kind)
                .getBytes(StandardCharsets.UTF_8));
        byte[] sealed = cipher.doFinal(plaintext.getBytes(StandardCharsets.UTF_8));
        byte[] whole = Arrays.copyOf(nonce, nonce.length + sealed.length);
        System.arraycopy(sealed, 0, whole, nonce.length, sealed.length);
        return Base64.getUrlEncoder().withoutPadding().encodeToString(whole);
    }

    static byte[] hex(String digits) {
        byte[] bytes = new byte[digits.length() / 2];
        for (int i = 0; i < bytes.length; i++) {
            bytes[i] = (byte) Integer.parseInt(digits.substring(2 * i, 2 * i + 2), 16);
        }
        return bytes;
    }

    static void check(boolean held, String failure) {
        if (!held) {
            throw new AssertionError(failure);
        }
    }
}
