//! Windows ASIO audio driver host.
//!
//! ASIO drivers are registered COM servers under `HKLM\SOFTWARE\ASIO`:
//! each driver key carries a CLSID and the driver DLL is the CLSID's
//! `InprocServer32`. The host loads the selected DLL's class factory,
//! creates the `IASIO` interface, negotiates the project sample rate and
//! buffer size, registers stereo output plus the driver's input channels
//! through `createBuffers`, and starts the driver. ASIO calls the
//! `bufferSwitch` callback on its own thread; the callback feeds the
//! engine's process callback and copies inputs into the existing lock-free
//! SPSC input queue. Only one running host owns the ASIO callbacks, as
//! ASIO drivers are single-client.
include!("win_asio_host_parts/part_001.rs");
include!("win_asio_host_parts/part_002.rs");
