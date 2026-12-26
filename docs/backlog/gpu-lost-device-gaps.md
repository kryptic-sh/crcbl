# Lost devices: what is unchecked

2026-10-02

`crcbl-vk` and `crcbl-dx12` report a retire timeline past its last submission as
`DeviceLost` ([how it was found](../ci.md)).

- **`crcbl-vk`'s `query_results`, `semaphore_value` and `wait_semaphores` have
  never run on a lost device.** Opening 21 devices in one process would lose
  one, on the RX 7900 XTX machine only: no Linux driver loses a device by count.
- **Metal's timeline reads count a failed command buffer as finished**
  (`SemaphoreEntry::reached`) and leave reporting it to
  `DeviceState::in_flight`. If Metal signals an event after a failed buffer,
  `poll_readback` with `after` and `wait_semaphores` could answer over unwritten
  memory. No test tries it: CI's Metal jobs run a paravirtual device, where a
  deliberately failed buffer could.
- **The twenty-device limit is one adapter and driver.** A machine whose limit
  is under the `gpu` test group's eight threads would need its own number. That
  group still allows eight D3D12 devices, and on an RX 9060 XT opens failed with
  12 at a time and not with 4 ([CI notes](../ci.md)); nothing between has been
  measured.
- Left as is: `take_command_pool`'s and the WSI waits read the raw values, which
  gate reuse and not finished work; `signal_semaphore` on a lost device fails as
  `InvalidDescriptor`.
