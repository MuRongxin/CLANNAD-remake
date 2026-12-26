// CLANNAD's Steamworks 1.37 library is Win32. Keep its ABI and lifetime
// separate from the x64 game. Only the player's verified DLL is loaded.
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <wincrypt.h>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <type_traits>

static_assert(sizeof(void*) == 4);
constexpr unsigned app = 324160;
constexpr const char* names[] = {
#include "achievements.inc"
};

static HMODULE load_api(const wchar_t* path) {
    // Pin the version before using its interface strings and callback layouts.
    constexpr unsigned char expected[] = {
        0x5d,0x58,0xf6,0xea,0x6d,0x46,0xd4,0x4c,0xc8,0x42,0x2f,0x3b,0xc0,0xf7,0x6b,0x9a,
        0x95,0xf5,0xe7,0xe1,0x40,0x07,0x88,0x7a,0x8e,0x1c,0xf5,0x4f,0xa7,0x7a,0x8e,0xac
    };
    HANDLE file = CreateFileW(path, GENERIC_READ, FILE_SHARE_READ, nullptr, OPEN_EXISTING, 0, nullptr);
    if (file == INVALID_HANDLE_VALUE) return nullptr;
    static BYTE data[213072];
    BYTE hash[32];
    DWORD read, size = sizeof hash;
    bool ok = GetFileSize(file, nullptr) == sizeof data
        && ReadFile(file, data, sizeof data, &read, nullptr) && read == sizeof data
        && CryptHashCertificate2(L"SHA256", 0, nullptr, data, read, hash, &size)
        && size == sizeof hash && !memcmp(hash, expected, size);
    HMODULE api = ok ? LoadLibraryExW(path, nullptr, LOAD_LIBRARY_SEARCH_SYSTEM32) : nullptr;
    CloseHandle(file);
    return api;
}

// CCallbackBase on Win32 has three thiscall slots followed by flags and ID.
// Received includes a packed CSteamID at byte 12. Stored only has game/result.
#pragma pack(push, 4)
struct Callback {
    struct Event { uint64_t game; int result; uint32_t low, high; };
    virtual void call(const Event* event, bool failed, uint64_t) { if (!failed) run(event); }
    virtual void run(const Event* event) {
        if (event->game == app && (!account || (uint64_t(event->high) << 32 | event->low) == account))
            result = event->result;
    }
    virtual int size() { return account ? 24 : 16; }
    int flags = 0, id;
    uint64_t account;
    int result = 0;
    Callback(int id, uint64_t account = 0) : id(id), account(account) {}
};
#pragma pack(pop)
static_assert(sizeof(Callback) == 24, "Win32 callback header must be 12 bytes");

static int session(HMODULE api, HANDLE input) {
    setvbuf(stderr, nullptr, _IONBF, 0);
    // The flat API exports use cdecl. Fail closed on missing entry points.
#define BIND(name, signature) \
    auto name = reinterpret_cast<std::add_pointer_t<signature>>(GetProcAddress(api, #name)); \
    if (!name) return 1
    BIND(SteamAPI_IsSteamRunning, bool());
    BIND(SteamAPI_Init, bool());
    BIND(SteamAPI_Shutdown, void());
    BIND(SteamAPI_RunCallbacks, void());
    BIND(SteamAPI_RegisterCallback, void(Callback*, int));
    BIND(SteamAPI_UnregisterCallback, void(Callback*));
    BIND(SteamClient, void*());
    BIND(SteamAPI_GetHSteamUser, int());
    BIND(SteamAPI_GetHSteamPipe, int());
    BIND(SteamAPI_ISteamClient_GetISteamUtils, void*(void*, int, const char*));
    using Interface = void*(void*, int, int, const char*);
    BIND(SteamAPI_ISteamClient_GetISteamApps, Interface);
    BIND(SteamAPI_ISteamClient_GetISteamUser, Interface);
    BIND(SteamAPI_ISteamClient_GetISteamUserStats, Interface);
    BIND(SteamAPI_ISteamUtils_GetAppID, unsigned(void*));
    BIND(SteamAPI_ISteamApps_BIsSubscribedApp, bool(void*, unsigned));
    BIND(SteamAPI_ISteamUser_GetSteamID, uint64_t(void*));
    BIND(SteamAPI_ISteamUserStats_RequestCurrentStats, bool(void*));
    BIND(SteamAPI_ISteamUserStats_GetAchievement, bool(void*, const char*, bool*));
    BIND(SteamAPI_ISteamUserStats_SetAchievement, bool(void*, const char*));
    BIND(SteamAPI_ISteamUserStats_StoreStats, bool(void*));
#undef BIND
    if (!SteamAPI_IsSteamRunning()) return 0;
    if (!SteamAPI_Init()) return 1;
    struct Shutdown { void (*stop)(); ~Shutdown() { stop(); } } shutdown{SteamAPI_Shutdown};
    auto client = SteamClient();
    int h = SteamAPI_GetHSteamUser(), pipe = SteamAPI_GetHSteamPipe();
    if (!client || !h || !pipe) return 1;
    auto utils = SteamAPI_ISteamClient_GetISteamUtils(client, pipe, "SteamUtils008");
    auto apps = SteamAPI_ISteamClient_GetISteamApps(client, h, pipe, "STEAMAPPS_INTERFACE_VERSION008");
    auto user = SteamAPI_ISteamClient_GetISteamUser(client, h, pipe, "SteamUser019");
    auto stats = SteamAPI_ISteamClient_GetISteamUserStats(client, h, pipe, "STEAMUSERSTATS_INTERFACE_VERSION011");
    if (!utils || !apps || !user || !stats || SteamAPI_ISteamUtils_GetAppID(utils) != app
        || !SteamAPI_ISteamApps_BIsSubscribedApp(apps, app)) return 1;
    const auto account = SteamAPI_ISteamUser_GetSteamID(user);
    if (!account) return 1;
    Callback received(1101, account), stored(1102);
    SteamAPI_RegisterCallback(&received, received.id);
    SteamAPI_RegisterCallback(&stored, stored.id);

    // Each input word is a snapshot of saved unlocks, ID n at bit n-1.
    // Keep unconfirmed writes separate: SetAchievement changes the local
    // Steam cache even if the following StoreStats fails.
    uint32_t wanted = 0, dirty = 0, done = 0;
    bool ready = false;
    Callback* pending = nullptr;
    ULONGLONG retry = 0, deadline = 0, exit_at = 0;
    int status = 0;
    for (;; Sleep(100)) {
        auto now = GetTickCount64();
        DWORD available, bytes;
        if (!exit_at) {
            if (!PeekNamedPipe(input, nullptr, 0, nullptr, &available, nullptr)) {
                exit_at = now + 3000;
                retry = 0;
            } else while (available >= sizeof(uint32_t)) {
                uint32_t bits;
                if (!ReadFile(input, &bits, sizeof bits, &bytes, nullptr) || bytes != sizeof bits) break;
                wanted |= bits;
                available -= bytes;
            }
        }
        if (exit_at && (now >= exit_at || !(wanted & ~done))) break;
        SteamAPI_RunCallbacks();
        if (SteamAPI_ISteamUser_GetSteamID(user) != account) { status = 1; break; }
        if (pending) {
            if (!pending->result && now < deadline) continue;
            if (pending->result != 1) {
                fprintf(stderr, "Steam callback %d failed or timed out (%d)\n", pending->id, pending->result);
                retry = now + 60000;
            } else if (pending == &received) {
                if (!WriteFile(GetStdHandle(STD_OUTPUT_HANDLE), &account, sizeof account, &bytes, nullptr)
                    || bytes != sizeof account) break;
                ready = true;
            } else {
                fprintf(stderr, "StoreStats confirmed: %08x\n", dirty);
                done |= dirty;
                dirty = 0;
            }
            pending = nullptr;
        }
        if (now < retry || (ready && !(wanted & ~done))) continue;
        deadline = now + 15000;
        if (!ready) {
            received.result = 0;
            if (SteamAPI_ISteamUserStats_RequestCurrentStats(stats)) pending = &received;
            else retry = now + 60000;
            continue;
        }
        for (unsigned i = 0; i < sizeof names / sizeof *names; ++i) {
            uint32_t bit = 1u << i;
            if (!(wanted & bit) || ((done | dirty) & bit)) continue;
            bool unlocked = false;
            if (SteamAPI_ISteamUserStats_GetAchievement(stats, names[i], &unlocked)) {
                if (unlocked) { done |= bit; continue; }
                if (SteamAPI_ISteamUserStats_SetAchievement(stats, names[i])) { dirty |= bit; continue; }
            }
            retry = now + 60000;
        }
        if (dirty) {
            stored.result = 0;
            if (SteamAPI_ISteamUserStats_StoreStats(stats)) pending = &stored;
            else retry = now + 60000;
        }
    }
    SteamAPI_UnregisterCallback(&stored);
    SteamAPI_UnregisterCallback(&received);
    return status;
}

int wmain(int argc, wchar_t** argv) {
    HANDLE input = GetStdHandle(STD_INPUT_HANDLE);
    if (argc != 2 || GetFileType(input) != FILE_TYPE_PIPE) return 0;
    HANDLE mutex = CreateMutexW(nullptr, FALSE, L"Local\\Springhill.Clannad.Steam.324160");
    if (!mutex || GetLastError() == ERROR_ALREADY_EXISTS) return 0;
    auto api = load_api(argv[1]);
    return api ? session(api, input) : 1;
}
