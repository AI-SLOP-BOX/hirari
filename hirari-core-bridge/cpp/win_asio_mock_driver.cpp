// Hirari Windows ASIO mock driver for runtime verification.
//
// This is not a product driver: it exists so the Windows ASIO host test
// (`audio_driver_host::win_asio::tests::mock_asio_driver_streams_audio_through_the_host_when_registered`)
// can exercise the full COM, callback, input-queue and reconfiguration path in a
// Windows guest without audio hardware. It registers two outputs and two inputs,
// injects +0.25 on input channel 1 and -0.50 on channel 2 into both double
// buffers, and calls `bufferSwitch` from a worker thread until `stop`.
//
// Build and register on Windows (example for a mingw cross build):
//   x86_64-w64-mingw32-g++ -O2 -shared -static -o mock_asio.dll win_asio_mock_driver.cpp
//   set ASIO_KEY=HKCU\Software\ASIO\Hirari Mock ASIO
//   reg add "%ASIO_KEY%" /v Description /t REG_SZ /d "Hirari Mock ASIO" /f
//   reg add "%ASIO_KEY%" /v CLSID /t REG_SZ /d "{11111111-2222-3333-4444-555555555555}" /f
//   reg add "HKCU\Software\Classes\CLSID\{11111111-2222-3333-4444-555555555555}\InprocServer32" /ve /t REG_SZ /d "C:\path\to\mock_asio.dll" /f
// The host reads per-user HKCU\SOFTWARE\ASIO registrations when no
// machine-wide driver is present, so no elevation is needed.

// Minimal ASIO 2.3 COM driver used only to verify Hirari's Windows ASIO host
// inside the Windows 11 QEMU guest. It exposes two outputs and two inputs,
// injects a constant +0.25 / -0.50 input signal into both double buffers and
// invokes the registered bufferSwitch callback from a worker thread.

#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

struct MockGuid {
    unsigned long data1;
    unsigned short data2;
    unsigned short data3;
    unsigned char data4[8];
};

struct IUnknownLike {
    virtual long __stdcall QueryInterface(const MockGuid* riid, void** ppv) = 0;
    virtual unsigned long __stdcall AddRef() = 0;
    virtual unsigned long __stdcall Release() = 0;
};

struct MockBufferInfo {
    long isInput;
    long channelNum;
    void* buffers[2];
};

struct MockCallbacks {
    void (*bufferSwitch)(long doubleBufferIndex, long directProcess);
    void (*sampleRateDidChange)(double sRate);
    long (*asioMessage)(long selector, long value, void* message, double* opt);
    void* (*bufferSwitchTimeInfo)(void* params, long doubleBufferIndex, long directProcess);
};

static volatile LONG g_running = 0;
static HANDLE g_thread = nullptr;
static void* g_buffers[64][2];
static long g_is_input[64];
static long g_channel[64];
static long g_count = 0;
static long g_frames = 0;
static const MockCallbacks* g_callbacks = nullptr;
static double g_rate = 48000.0;

static DWORD WINAPI worker(LPVOID) {
    long index = 0;
    while (g_running) {
        const MockCallbacks* callbacks = g_callbacks;
        long count = g_count;
        long frames = g_frames;
        for (long i = 0; i < count; ++i) {
            if (!g_is_input[i]) {
                continue;
            }
            float value = (g_channel[i] == 0) ? 0.25f : -0.5f;
            for (long b = 0; b < 2; ++b) {
                float* plane = (float*)g_buffers[i][b];
                if (plane) {
                    for (long f = 0; f < frames; ++f) {
                        plane[f] = value;
                    }
                }
            }
        }
        if (callbacks && callbacks->bufferSwitch) {
            callbacks->bufferSwitch(index, 0);
        }
        index = 1 - index;
        Sleep(5);
    }
    return 0;
}

class MockAsio : public IUnknownLike {
    long refs = 1;

public:
    virtual long __stdcall QueryInterface(const MockGuid*, void** ppv) {
        if (ppv) *ppv = this;
        return 0;
    }
    virtual unsigned long __stdcall AddRef() { return (unsigned long)++refs; }
    virtual unsigned long __stdcall Release() {
        long value = --refs;
        if (value <= 0) delete this;
        return (unsigned long)value;
    }
    virtual long __stdcall init(void*) { return 1; }
    virtual void __stdcall getDriverName(char* name) {
        if (name) strncpy(name, "Hirari Mock ASIO", 32);
    }
    virtual long __stdcall getDriverVersion() { return 1; }
    virtual void __stdcall getErrorMessage(char* string) {
        if (string) strncpy(string, "ok", 128);
    }
    virtual long __stdcall start() {
        if (g_running) return 0;
        if (!g_callbacks || g_count == 0) return -1000;
        g_running = 1;
        g_thread = CreateThread(nullptr, 0, worker, nullptr, 0, nullptr);
        if (!g_thread) {
            g_running = 0;
            return -1000;
        }
        return 0;
    }
    virtual long __stdcall stop() {
        if (!g_running) return 0;
        g_running = 0;
        if (g_thread) {
            WaitForSingleObject(g_thread, INFINITE);
            CloseHandle(g_thread);
            g_thread = nullptr;
        }
        return 0;
    }
    virtual long __stdcall getChannels(long* inputs, long* outputs) {
        if (inputs) *inputs = 2;
        if (outputs) *outputs = 2;
        return 0;
    }
    virtual long __stdcall getLatencies(long* input, long* output) {
        if (input) *input = 256;
        if (output) *output = 256;
        return 0;
    }
    virtual long __stdcall getBufferSize(long* minimum, long* maximum, long* preferred, long* granularity) {
        if (minimum) *minimum = 64;
        if (maximum) *maximum = 1024;
        if (preferred) *preferred = 512;
        if (granularity) *granularity = 0;
        return 0;
    }
    virtual long __stdcall canSampleRate(double rate) {
        return (rate == 44100.0 || rate == 48000.0) ? 0 : -1000;
    }
    virtual long __stdcall getSampleRate(double* rate) {
        if (rate) *rate = g_rate;
        return 0;
    }
    virtual long __stdcall setSampleRate(double rate) {
        if (rate == 44100.0 || rate == 48000.0) {
            g_rate = rate;
            return 0;
        }
        return -1000;
    }
    virtual long __stdcall getClockSources(void*, long* numSources) {
        if (numSources) *numSources = 1;
        return 0;
    }
    virtual long __stdcall setClockSource(long) { return 0; }
    virtual long __stdcall getSamplePosition(void*, void*) { return 0; }
    virtual long __stdcall getChannelInfo(void*) { return 0; }
    virtual long __stdcall createBuffers(void* info_ptr, long count, long bufferSize, const void* callbacks) {
        disposeBuffers();
        if (!info_ptr || count <= 0 || count > 64 || bufferSize <= 0 || !callbacks) return -1000;
        MockBufferInfo* info = (MockBufferInfo*)info_ptr;
        for (long i = 0; i < count; ++i) {
            void* first = calloc((size_t)bufferSize, sizeof(float));
            void* second = calloc((size_t)bufferSize, sizeof(float));
            if (!first || !second) {
                free(first);
                free(second);
                disposeBuffers();
                return -1000;
            }
            info[i].buffers[0] = first;
            info[i].buffers[1] = second;
            g_buffers[i][0] = first;
            g_buffers[i][1] = second;
            g_is_input[i] = (info[i].isInput != 0) ? 1 : 0;
            g_channel[i] = info[i].channelNum;
        }
        g_count = count;
        g_frames = bufferSize;
        g_callbacks = (const MockCallbacks*)callbacks;
        return 0;
    }
    virtual long __stdcall disposeBuffers() {
        stop();
        for (long i = 0; i < g_count; ++i) {
            free(g_buffers[i][0]);
            free(g_buffers[i][1]);
            g_buffers[i][0] = nullptr;
            g_buffers[i][1] = nullptr;
        }
        g_count = 0;
        g_frames = 0;
        g_callbacks = nullptr;
        return 0;
    }
    virtual long __stdcall controlPanel() { return 0; }
    virtual long __stdcall future(long, void*) { return 0; }
    virtual long __stdcall outputReady() { return 0; }
};

class MockFactory : public IUnknownLike {
public:
    virtual long __stdcall QueryInterface(const MockGuid*, void** ppv) {
        if (ppv) *ppv = this;
        return 0;
    }
    virtual unsigned long __stdcall AddRef() { return 1; }
    virtual unsigned long __stdcall Release() { return 1; }
    virtual long __stdcall CreateInstance(void*, const MockGuid*, void** ppv) {
        if (!ppv) return -2147467262L;
        *ppv = new MockAsio();
        return *ppv ? 0 : -2147024882L;
    }
    virtual long __stdcall LockServer(long) { return 0; }
};

static MockFactory g_factory;

extern "C" __declspec(dllexport) long __stdcall DllGetClassObject(
    const MockGuid*, const MockGuid*, void** ppv) {
    if (!ppv) return -2147467262L;
    *ppv = &g_factory;
    return 0;
}

extern "C" BOOL WINAPI DllMain(HINSTANCE, DWORD, LPVOID) {
    return TRUE;
}
