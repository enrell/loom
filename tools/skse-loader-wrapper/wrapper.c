// Stands in for skse64_loader.exe under Loom's mounted view: starts the real
// loader, then waits for the game it launched, so the virtual Data folder
// stays mounted while the game runs. Carries SKSE's own version resource,
// because plugins (Improved Camera) read it to check the SKSE version.
#include <windows.h>
#include <tlhelp32.h>
#include <stdio.h>
#include <wchar.h>

static FILE* g_log;

static void Log(const char* fmt, ...)
{
	if (!g_log) return;
	SYSTEMTIME t;
	GetLocalTime(&t);
	fprintf(g_log, "%02d:%02d:%02d.%03d ", t.wHour, t.wMinute, t.wSecond, t.wMilliseconds);
	va_list args;
	va_start(args, fmt);
	vfprintf(g_log, fmt, args);
	va_end(args);
	fputc('\n', g_log);
	fflush(g_log);
}

// The game process the loader started: SkyrimSE.exe created after a_since.
static DWORD FindGame(ULONGLONG a_since)
{
	DWORD found = 0;
	ULONGLONG newest = 0;
	HANDLE snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
	if (snap == INVALID_HANDLE_VALUE) return 0;
	PROCESSENTRY32W pe = { sizeof(pe) };
	for (BOOL ok = Process32FirstW(snap, &pe); ok; ok = Process32NextW(snap, &pe)) {
		if (_wcsicmp(pe.szExeFile, L"SkyrimSE.exe") != 0) continue;
		HANDLE p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pe.th32ProcessID);
		if (!p) continue;
		FILETIME created, exited, kernel, user;
		if (GetProcessTimes(p, &created, &exited, &kernel, &user)) {
			ULONGLONG c = ((ULONGLONG)created.dwHighDateTime << 32) | created.dwLowDateTime;
			if (c >= a_since && c >= newest) {
				newest = c;
				found = pe.th32ProcessID;
			}
		}
		CloseHandle(p);
	}
	CloseHandle(snap);
	return found;
}

int WINAPI wWinMain(HINSTANCE inst, HINSTANCE prev, PWSTR args, int show)
{
	wchar_t dir[MAX_PATH], path[MAX_PATH], logPath[MAX_PATH];
	GetModuleFileNameW(NULL, dir, MAX_PATH);
	wchar_t* slash = wcsrchr(dir, L'\\');
	if (slash) *slash = 0;
	DWORD n = GetTempPathW(MAX_PATH, logPath);
	if (n) {
		wcscat_s(logPath, MAX_PATH, L"skse_wrapper.log");
		g_log = _wfopen(logPath, L"a");
	}
	Log("start pid=%lu", GetCurrentProcessId());

	swprintf(path, MAX_PATH, L"\"%s\\skse64_loader_real.exe\" %s", dir, args ? args : L"");
	FILETIME now;
	GetSystemTimeAsFileTime(&now);
	ULONGLONG since = ((ULONGLONG)now.dwHighDateTime << 32) | now.dwLowDateTime;

	STARTUPINFOW si = { sizeof(si) };
	PROCESS_INFORMATION pi;
	if (!CreateProcessW(NULL, path, NULL, NULL, FALSE, 0, NULL, dir, &si, &pi)) {
		Log("could not start the real loader: error %lu", GetLastError());
		return 1;
	}
	Log("real pid=%lu", pi.dwProcessId);
	WaitForSingleObject(pi.hProcess, INFINITE);
	DWORD code = 0;
	GetExitCodeProcess(pi.hProcess, &code);
	CloseHandle(pi.hThread);
	CloseHandle(pi.hProcess);
	Log("real exit=%lu", code);

	// The loader returns as soon as the game is running; wait for the game.
	DWORD game = 0;
	for (int i = 0; i < 100 && !game; ++i) {
		game = FindGame(since);
		if (!game) Sleep(100);
	}
	if (!game) {
		Log("no game process found");
		return (int)code;
	}
	HANDLE h = OpenProcess(SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, FALSE, game);
	if (!h) {
		Log("could not open the game: error %lu", GetLastError());
		return (int)code;
	}
	Log("skyrim pid=%lu waiting", game);
	WaitForSingleObject(h, INFINITE);
	DWORD gameCode = 0;
	GetExitCodeProcess(h, &gameCode);
	CloseHandle(h);
	Log("skyrim exit=%lu", gameCode);
	return 0;
}
