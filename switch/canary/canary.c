// NSP launch canary: the smallest libnx program, packed exactly like the game NSP (same
// hacBrewPack, a self-made npdm with an unsigned ACID). If even this shows
// "Unable to start software" the console refuses every self-made NSP (Atmosphere's loader is not
// patched for ACID signatures), whatever the game does. If it starts, it prints what it sees and
// writes the same to sdmc:/switch/clannad-remake/nsp-canary-<title id>.txt.
// Built by switch/scripts/make-nsp-kit.sh (devkitA64 + libnx), shipped as nsp-kit/canary/main.
#include <inttypes.h>
#include <stdarg.h>
#include <stdio.h>
#include <string.h>
#include <sys/stat.h>
#include <switch.h>

static FILE *g_log;

static void out(const char *fmt, ...) {
    va_list ap;
    va_start(ap, fmt);
    vprintf(fmt, ap);
    va_end(ap);
    if (g_log) {
        va_start(ap, fmt);
        vfprintf(g_log, fmt, ap);
        va_end(ap);
    }
}

int main(int argc, char **argv) {
    (void)argc;
    (void)argv;
    consoleInit(NULL);
    padConfigureInput(1, HidNpadStyleSet_NpadStandard);
    PadState pad;
    padInitializeDefault(&pad);

    u64 tid = 0;
    svcGetInfo(&tid, InfoType_ProgramId, CUR_PROCESS_HANDLE, 0);
    char path[96];
    mkdir("sdmc:/switch", 0777);
    mkdir("sdmc:/switch/clannad-remake", 0777);
    snprintf(path, sizeof path, "sdmc:/switch/clannad-remake/nsp-canary-%016" PRIX64 ".txt", tid);
    g_log = fopen(path, "w");

    out("CLANNAD NSP canary: OK, this NSP started.\n");
    out("(NSP canary: the console accepted a self-made NSP.)\n\n");
    out("title id      %016" PRIX64 "\n", tid);
    u32 hos = hosversionGet();
    out("firmware      %u.%u.%u\n", HOSVER_MAJOR(hos), HOSVER_MINOR(hos), HOSVER_MICRO(hos));
    u64 ams = 0;
    if (R_SUCCEEDED(splInitialize())) {
        if (R_SUCCEEDED(splGetConfig((SplConfigItem)65000, &ams)))
            out("atmosphere    %u.%u.%u\n", (unsigned)((ams >> 56) & 0xFF),
                (unsigned)((ams >> 48) & 0xFF), (unsigned)((ams >> 40) & 0xFF));
        splExit();
    }
    out("nso (no hbl)  %s\n", envIsNso() ? "yes" : "no");
    out("applet type   %d\n", (int)appletGetAppletType());
    u64 total = 0, used = 0;
    svcGetInfo(&total, InfoType_TotalMemorySize, CUR_PROCESS_HANDLE, 0);
    svcGetInfo(&used, InfoType_UsedMemorySize, CUR_PROCESS_HANDLE, 0);
    out("memory        %" PRIu64 " MiB total, %" PRIu64 " MiB used\n", total >> 20, used >> 20);

    // Only meaningful with a NACP that asks for a user at launch (variant U).
    Result rc = accountInitialize(AccountServiceType_Application);
    if (R_SUCCEEDED(rc)) {
        AccountUid uid = {0};
        rc = accountGetPreselectedUser(&uid);
        out("launch user   %s (rc 0x%X)\n", R_SUCCEEDED(rc) ? "selected" : "none", rc);
        if (R_SUCCEEDED(rc) && accountUidIsValid(&uid)) {
            rc = fsdevMountSaveData("save", tid, uid);
            out("save mount    %s (rc 0x%X)\n", R_SUCCEEDED(rc) ? "ok" : "failed (normal before the first save is created)", rc);
            if (R_SUCCEEDED(rc)) fsdevUnmountDevice("save");
        }
        accountExit();
    } else {
        out("account       init failed (rc 0x%X)\n", rc);
    }
    out("\nlog: %s\n", g_log ? path : "(could not write to the SD card)");
    if (g_log) {
        fclose(g_log);
        g_log = NULL;
    }
    printf("\nPress + to exit.\n");

    while (appletMainLoop()) {
        padUpdate(&pad);
        if (padGetButtonsDown(&pad) & HidNpadButton_Plus) break;
        consoleUpdate(NULL);
    }
    consoleExit(NULL);
    return 0;
}
