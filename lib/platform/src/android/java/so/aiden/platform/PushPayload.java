package ca.rbc.aidenstudio.platform;

import java.nio.charset.StandardCharsets;
import java.security.GeneralSecurityException;
import java.util.Base64;
import javax.crypto.Cipher;
import javax.crypto.spec.GCMParameterSpec;
import javax.crypto.spec.SecretKeySpec;

/**
 * Opens the sealed text of a pushed notification (the platform repo's apps/push/README.md, "Sealed
 * payloads"): the host seals it with the key the phone gave it for one grant, so
 * the gateway and Google carry only ciphertext.
 *
 * {@code sealed} is base64url of a 96-bit nonce, the AES-256-GCM ciphertext and its
 * 128-bit tag. The grant, the notification's id and its kind are authenticated with
 * it: a payload moved to another of them does not open. A grant pushes only for
 * ids that carry its name (owns).
 *
 * Nothing here needs Android: tools/android/test-push.sh runs it on the host JVM
 * against the known answer every implementation shares.
 */
final class PushPayload {
    private static final int NONCE_BYTES = 12;
    private static final int TAG_BITS = 128;
    private static final String CONTEXT = "aiden-push v1";
    // Between a grant and the pane's number in the id of what the grant pushes.
    private static final String PANE = ".pane-";

    private PushPayload() {}

    /**
     * Whether {@code id} is one {@code grant} may push for: the grant, ".pane-" and
     * a pane's number in ASCII digits. So nothing pushed takes the place of a
     * notification the app posted itself, or of another grant's.
     */
    static boolean owns(String grant, String id) {
        int digits = grant.length() + PANE.length();
        if (id.length() <= digits || !id.startsWith(grant)
                || !id.startsWith(PANE, grant.length())) {
            return false;
        }
        for (int i = digits; i < id.length(); i++) {
            if (id.charAt(i) < '0' || id.charAt(i) > '9') {
                return false;
            }
        }
        return true;
    }

    /**
     * The plaintext of {@code sealed}, or null when it does not open: it is not
     * base64url, is shorter than a nonce and a tag, or was sealed with another key
     * or for another grant, id or kind.
     */
    static String open(byte[] key, String grant, String id, String kind, String sealed) {
        byte[] bytes;
        try {
            bytes = Base64.getUrlDecoder().decode(sealed);
        } catch (IllegalArgumentException malformed) {
            return null;
        }
        if (bytes.length < NONCE_BYTES + TAG_BITS / 8) {
            return null;
        }
        String aad = CONTEXT + '\0' + grant + '\0' + id + '\0' + kind;
        try {
            Cipher cipher = Cipher.getInstance("AES/GCM/NoPadding");
            cipher.init(Cipher.DECRYPT_MODE, new SecretKeySpec(key, "AES"),
                    new GCMParameterSpec(TAG_BITS, bytes, 0, NONCE_BYTES));
            cipher.updateAAD(aad.getBytes(StandardCharsets.UTF_8));
            byte[] plaintext = cipher.doFinal(bytes, NONCE_BYTES, bytes.length - NONCE_BYTES);
            return new String(plaintext, StandardCharsets.UTF_8);
        } catch (GeneralSecurityException refused) {
            return null;
        }
    }
}
