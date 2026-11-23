/* Unix benchmark helper: launch from a small fresh process so Python fixture
 * generation cannot contaminate the child's pre-exec RSS high-water mark. */
#include <sys/resource.h>
#include <sys/wait.h>
#include <unistd.h>
#include <stdio.h>
#include <stdlib.h>
int main(int argc, char **argv) {
    if (argc < 2) return 2;
    pid_t pid = fork();
    if (pid < 0) return 2;
    if (pid == 0) { execv(argv[1], argv + 1); _exit(127); }
    int status;
    struct rusage usage;
    if (wait4(pid, &status, 0, &usage) < 0) return 2;
    long peak_rss_kib = usage.ru_maxrss;
#ifdef __APPLE__
    peak_rss_kib /= 1024;
#endif
    fprintf(stderr, "peak_rss_kib=%ld\n", peak_rss_kib);
    return WIFEXITED(status) ? WEXITSTATUS(status) : 128 + WTERMSIG(status);
}
