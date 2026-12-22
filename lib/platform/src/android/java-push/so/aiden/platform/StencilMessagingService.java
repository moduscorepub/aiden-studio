package ca.rbc.aidenstudio.platform;

import android.content.Context;
import android.util.Log;
import com.google.android.gms.tasks.Task;
import com.google.firebase.messaging.FirebaseMessaging;
import com.google.firebase.messaging.FirebaseMessagingService;
import com.google.firebase.messaging.RemoteMessage;
import java.io.IOException;
import java.util.Map;
import org.json.JSONException;
import org.json.JSONObject;

/**
 * Firebase Cloud Messaging's side of pushed notifications: the registration token
 * for native code's Host::register_push (push.rs), and the messages a host sends
 * through the push gateway (the platform repo's apps/push/README.md), shown as notifications.
 *
 * A message carries its grant, the notification's id and kind, and the text sealed
 * with the grant's key. The system delivers it whether or not the app runs: often
 * to a process it started for the message alone, with no activity and no native
 * code. So everything here is Java: the key comes from PushStore, where the app
 * left it, PushPayload opens the text, and AidenNotifications posts it under the
 * message's id, where a tap opens the app like one on a notification it posted
 * itself.
 *
 * The gateway and Google can do no more than drop or delay a notification: a
 * message acts only when its id is its grant's (PushPayload.owns), its payload
 * opens as its kind, and its seq is newer than what was shown
 * (PushStore.advance). That holds for the kind that takes a notification away as
 * for those that show one.
 *
 * A message of the kind activity carries what the host's agents do instead, as a
 * content state: LiveUpdate shows it as the grant's live update. Its id must be
 * that update's (LiveUpdateState.owns), never a pane's, and the update is the
 * only notification it reaches. It has no payload of its own: the text sealed
 * inside the content state says all that shows, its number included, and one
 * that does not open with the grant's key shows nothing.
 *
 * This is the only source that needs Firebase: tools/android/build.sh compiles it
 * into APKs built with a Firebase project, and AidenActivity reaches it by name.
 */
public final class AidenMessagingService extends FirebaseMessagingService {
    private static final String TAG = "aiden";
    // The kind that takes a notification away instead of showing one.
    private static final String CLEAR = "clear";
    // The kind of a pane waiting on the user: the channel that interrupts. Every
    // other kind tells of a turn that ended.
    private static final String NEEDS_YOU = "needs-you";
    // The channels, under the names the app posts to them with (Aiden's notices.rs):
    // a channel whose first notification is a pushed one is created here.
    private static final String NEEDS_YOU_CHANNEL = "needs-you";
    private static final String TURNS_CHANNEL = "turns";

    /**
     * Called by AidenActivity.registerPush, by name: asks Firebase for the
     * registration token and hands it, or why there is none, to
     * AidenActivity.pushToken (on the UI thread, or here when Firebase refuses
     * at once).
     */
    static void requestToken(Context context) {
        Task<String> token;
        try {
            token = FirebaseMessaging.getInstance().getToken();
        } catch (IllegalStateException unconfigured) {
            // No default FirebaseApp: the APK's Firebase strings name no project.
            AidenActivity.pushToken(null, context.getString(R.string.push_not_configured));
            return;
        }
        token.addOnCompleteListener(done -> {
            if (done.isSuccessful()) {
                AidenActivity.pushToken(done.getResult(), null);
            } else {
                AidenActivity.pushToken(null, reason(context, done.getException()));
            }
        });
    }

    /** Why Firebase gave no token, for a settings screen. */
    private static String reason(Context context, Exception error) {
        String code = error == null ? null : error.getMessage();
        if (code == null) {
            return context.getString(R.string.push_no_token);
        }
        // Google's errors come as codes, wrapped in the exceptions that carried them.
        if (code.contains("MISSING_INSTANCEID_SERVICE")) {
            return context.getString(R.string.push_no_play_services);
        }
        if (code.contains("SERVICE_NOT_AVAILABLE")) {
            return context.getString(R.string.push_unreachable);
        }
        return context.getString(R.string.push_refused, code);
    }

    /** Firebase replaced the registration token (its own thread). */
    @Override
    public void onNewToken(String token) {
        AidenActivity.pushToken(token, null);
    }

    /** A host's message arrived (Firebase's thread, one message at a time). */
    @Override
    public void onMessageReceived(RemoteMessage message) {
        Map<String, String> data = message.getData();
        String grant = data.get("grant");
        String id = data.get("id");
        String kind = data.get("kind");
        String sealed = data.get("sealed");
        if (grant == null || id == null || kind == null) {
            Log.w(TAG, "pushed message dropped: it lacks a grant, id or kind");
            return;
        }
        if (LiveUpdateState.KIND.equals(kind)) {
            if (!LiveUpdateState.owns(grant, id)) {
                Log.w(TAG, "pushed live update dropped: its id is not its grant's update");
                return;
            }
            LiveUpdate.pushed(this, grant, data);
            return;
        }
        if (sealed == null) {
            Log.w(TAG, "pushed message dropped: it lacks a payload");
            return;
        }
        if (!PushPayload.owns(grant, id)) {
            Log.w(TAG, "pushed message dropped: its id is not one of its grant's");
            return;
        }
        PushStore store = AidenActivity.pushStore(this);
        PushStore.Key key = store.key(grant);
        if (key == null) {
            Log.w(TAG, "pushed message dropped: no key for its grant");
            return;
        }
        // Every kind, clear included, acts only once its payload opened as that
        // kind and its seq passed the ledger: an old or forged clear removes nothing.
        long seq;
        String title;
        String body;
        try {
            String plaintext = PushPayload.open(key.key, grant, id, kind, sealed);
            if (plaintext == null) {
                Log.w(TAG, "pushed message dropped: its payload does not open");
                return;
            }
            JSONObject text = new JSONObject(plaintext);
            seq = text.getLong("seq");
            title = text.optString("title");
            body = text.optString("body");
        } catch (JSONException malformed) {
            Log.w(TAG, "pushed message dropped: its payload is not a notification");
            return;
        }
        try {
            if (!store.advance(grant, id, seq)) {
                Log.i(TAG, "pushed message dropped: a newer one was shown");
                return;
            }
        } catch (IOException error) {
            Log.w(TAG, "cannot record the pushed message's seq", error);
        }
        if (CLEAR.equals(kind)) {
            AidenNotifications.remove(this, id);
            return;
        }
        boolean urgent = NEEDS_YOU.equals(kind);
        if (title.isEmpty()) {
            title = getString(urgent ? R.string.live_waiting_title : R.string.push_turn_finished_title);
        }
        if (body.isEmpty()) {
            body = getString(urgent ? R.string.push_needs_you_body : R.string.push_turn_finished_body);
        }
        String host = key.host.isEmpty() ? null : key.host;
        if (!AidenNotifications.postPushed(this, id, title, host, body,
                urgent ? NEEDS_YOU_CHANNEL : TURNS_CHANNEL,
                getString(urgent ? R.string.push_needs_you : R.string.push_turn_finished),
                getString(urgent ? R.string.push_needs_you_description
                        : R.string.push_turn_finished_description), urgent)) {
            Log.i(TAG, "pushed message not shown: the app's notifications are off");
        }
    }
}
