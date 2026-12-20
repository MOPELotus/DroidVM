#include <jni.h>

#define OWNER "org/droidvm/lifecycle/ProbeCallback"

static jint call(JNIEnv *env, jclass owner, jobject target, jboolean missing) {
    jclass cls = (*env)->GetObjectClass(env, target);
    if (!cls) return -1;
    jmethodID method = (*env)->GetMethodID(env, cls, missing ? "missing" : "answer", "()I");
    if (!method) return -2;
    return (*env)->CallIntMethod(env, target, method);
}

static jint overrides(JNIEnv *env, jclass owner, jobject target) {
    jclass cls = (*env)->GetObjectClass(env, target);
    if (!cls) return -1;
    jmethodID hash = (*env)->GetMethodID(env, cls, "hashCode", "()I");
    if (!hash || (*env)->CallIntMethod(env, target, hash) != 73) return -2;
    jmethodID equal = (*env)->GetMethodID(env, cls, "equals", "(Ljava/lang/Object;)Z");
    if (!equal || !(*env)->CallBooleanMethod(env, target, equal, target)) return -3;
    jmethodID text = (*env)->GetMethodID(env, cls, "toString", "()Ljava/lang/String;");
    if (!text) return -4;
    jstring string = (*env)->CallObjectMethod(env, target, text);
    if (!string) return -5;
    return (*env)->GetStringLength(env, string);
}

JNIEXPORT jint JNI_OnLoad(JavaVM *vm, void *reserved) {
    JNIEnv *env;
    if ((*vm)->GetEnv(vm, (void **)&env, JNI_VERSION_1_6) != JNI_OK) return JNI_ERR;
    jclass owner = (*env)->FindClass(env, OWNER);
    if (!owner) return JNI_ERR;
    static const JNINativeMethod methods[] = {
        {"callAbstract", "(L" OWNER ";Z)I", call},
        {"callInterface", "(L" OWNER "$Listener;Z)I", call},
        {"overrides", "(L" OWNER ";)I", overrides},
    };
    if ((*env)->RegisterNatives(env, owner, methods, 3) != JNI_OK) return JNI_ERR;
    return JNI_VERSION_1_6;
}
