package ca.rbc.aidenstudio.platform;

import android.text.InputType;

import java.lang.reflect.Field;
import java.lang.reflect.InvocationTargetException;
import java.lang.reflect.Method;

/** Host regression for numbered IME edits reaching the activity's JNI boundary. */
public final class AidenActivityDispatchTest {
    private static final Class<AidenActivity> ACTIVITY = AidenActivity.class;

    private AidenActivityDispatchTest() {}

    /**
     * A terminal whose input takes no input method asks for raw keys (a visible
     * password: keyboards commit each key, suggest nothing); otherwise it keeps
     * plain text, still without suggestions.
     */
    private static void checkInputTypes() {
        int raw = AidenActivity.editorInputType(true);
        int composing = AidenActivity.editorInputType(false);
        int variation = InputType.TYPE_MASK_VARIATION;
        int suggestions = InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS;
        if ((raw & InputType.TYPE_MASK_CLASS) != InputType.TYPE_CLASS_TEXT
                || (raw & variation) != InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD
                || (raw & suggestions) == 0) {
            throw new AssertionError("Raw keys are not a visible password: " + raw);
        }
        if ((composing & InputType.TYPE_MASK_CLASS) != InputType.TYPE_CLASS_TEXT
                || (composing & variation) != InputType.TYPE_TEXT_VARIATION_NORMAL
                || (composing & suggestions) == 0) {
            throw new AssertionError("Composing input is not plain text: " + composing);
        }
    }

    /** Runs against the real Android SDK jar; no Android runtime or native library is loaded. */
    public static void main(String[] args) throws Exception {
        // SDK constructors throw "Stub!" outside Android. Allocate only the activity's
        // Java state: setTextInput and send need no framework services while editor
        // is null. The production source is compiled unchanged beside this test.
        Class<?> unsafeClass = Class.forName("sun.misc.Unsafe");
        Field singleton = unsafeClass.getDeclaredField("theUnsafe");
        singleton.setAccessible(true);
        Object unsafe = singleton.get(null);
        Method allocate = unsafeClass.getMethod("allocateInstance", Class.class);
        AidenActivity activity = (AidenActivity) allocate.invoke(unsafe, ACTIVITY);
        Method send = ACTIVITY.getDeclaredMethod("send", long.class, int.class,
                String.class, int.class, int.class);
        send.setAccessible(true);

        activity.setTextInput(41, true, false, true, false);
        Field event = ACTIVITY.getDeclaredField("SELECT");
        event.setAccessible(true);
        try {
            send.invoke(activity, 41L, event.getInt(null), "", 0, 0);
            throw new AssertionError("Selection returned without reaching the unlinked JNI boundary");
        } catch (InvocationTargetException invocation) {
            Throwable cause = invocation.getCause();
            // The real native declaration is intentionally unlinked on this JVM.
            // Recursion instead throws StackOverflowError; another failure must not
            // masquerade as successful dispatch to nativeEdit.
            if (!(cause instanceof UnsatisfiedLinkError)) {
                throw new AssertionError("Selection did not reach nativeEdit", cause);
            }
            StackTraceElement[] trace = cause.getStackTrace();
            if (trace.length == 0 || !trace[0].getClassName().equals(ACTIVITY.getName())
                    || !trace[0].getMethodName().equals("nativeEdit")
                    || !trace[0].isNativeMethod()) {
                throw new AssertionError("Selection reached the wrong JNI boundary", cause);
            }
        }
        checkInputTypes();
        System.out.println("Android IME dispatch regression passed");
    }
}
