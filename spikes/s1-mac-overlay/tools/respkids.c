// Lists every process whose "responsible process" is <pid> (how macOS attributes XPC helpers such as
// com.apple.WebKit.WebContent / GPU / Networking to the app that asked for them; Activity Monitor
// groups by it). Usage: respkids <pid>      respkids -q <pid...>  (print each pid's responsible pid)
#include <libproc.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

extern int responsibility_get_pid_responsible_for_pid(pid_t pid);

int main(int argc, char **argv) {
    if (argc < 2) { fprintf(stderr, "usage: respkids <pid> | respkids -q <pid...>\n"); return 2; }
    if (strcmp(argv[1], "-q") == 0) {
        for (int i = 2; i < argc; i++) {
            pid_t p = (pid_t)atoi(argv[i]);
            printf("%d -> %d\n", p, responsibility_get_pid_responsible_for_pid(p));
        }
        return 0;
    }
    pid_t target = (pid_t)atoi(argv[1]);
    int cap = proc_listallpids(NULL, 0) + 64;
    pid_t *pids = calloc((size_t)cap, sizeof(pid_t));
    int n = proc_listallpids(pids, cap * (int)sizeof(pid_t));
    for (int i = 0; i < n; i++) {
        if (pids[i] == 0 || pids[i] == target) continue;
        if (responsibility_get_pid_responsible_for_pid(pids[i]) != target) continue;
        char path[PROC_PIDPATHINFO_MAXSIZE] = "";
        proc_pidpath(pids[i], path, sizeof path);
        printf("%d %s\n", pids[i], path);
    }
    return 0;
}
