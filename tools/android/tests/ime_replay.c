// The native side of AidenActivity for ImeReplayTest: nativeEdit hands each
// edit to the test's simulated native field (ImeReplayTest.edit) instead of
// the app's queue.
#include <jni.h>

JNIEXPORT void JNICALL Java_so_aiden_platform_AidenActivity_nativeEdit(
		JNIEnv *env, jclass activity, jlong generation, jlong seq, jint kind, jstring text,
		jint start, jint end) {
	(void)activity;
	jclass test = (*env)->FindClass(env, "so/aiden/platform/ImeReplayTest");
	if (test == NULL) {
		return;
	}
	jmethodID edit =
			(*env)->GetStaticMethodID(env, test, "edit", "(JJILjava/lang/String;II)V");
	if (edit != NULL) {
		(*env)->CallStaticVoidMethod(env, test, edit, generation, seq, kind, text, start, end);
	}
	(*env)->DeleteLocalRef(env, test);
}
