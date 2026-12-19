// No libc dependency. The constructor and JNI entry each append one digit.
unsigned long probe_trace;

const char *probe_process;

__attribute__((constructor)) static void initialize(int argc, char **argv, char **envp) {
    (void)envp;
    if (argc == 1 && argv[1] == 0) probe_process = argv[0];
    probe_trace = 10 * probe_trace + 1;
}

int JNI_OnLoad(void *vm, void *reserved) {
    (void)vm;
    (void)reserved;
    probe_trace = 10 * probe_trace + 2;
    return 0x00010006;
}
