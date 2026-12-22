package ca.rbc.aidenstudio.platform;

import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.util.Log;

/**
 * Hears the buttons of the app's notifications (AidenNotifications.ACTION_BUTTON),
 * so that pressing one answers the notification without bringing the activity
 * forward.
 *
 * The press goes to native code, which runs only under the activity. When the
 * system ended the process since the notification was posted, the broadcast
 * starts a process with no activity and no native code in it: the press is
 * dropped and the notification stays, so tapping it still opens the app.
 */
public final class NotificationReceiver extends BroadcastReceiver {
    private static final String TAG = "aiden";

    @Override
    public void onReceive(Context context, Intent intent) {
        if (!AidenNotifications.ACTION_BUTTON.equals(intent.getAction())) {
            return;
        }
        String id = intent.getStringExtra(AidenNotifications.EXTRA_ID);
        String action = intent.getStringExtra(AidenNotifications.EXTRA_ACTION);
        if (id == null || action == null) {
            return;
        }
        if (AidenActivity.notificationButton(id, action)) {
            // A button, unlike a tap on the notification, leaves it in the shade.
            AidenNotifications.remove(context, id);
        } else {
            Log.i(TAG, "notification button dropped: native code is not running");
        }
    }
}
