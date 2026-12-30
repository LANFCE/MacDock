"""Windows PDH wildcard counters. Keep one query, never start typeperf per tick."""
import ctypes as c


class Value(c.Structure):
    _fields_ = [("status", c.c_uint32), ("value", c.c_double)]


class Item(c.Structure):
    _fields_ = [("name", c.c_wchar_p), ("data", Value)]


class Gpu:
    def __init__(self):
        self.dll = c.WinDLL("pdh")
        self.query = c.c_void_p()
        self.counters = {}
        if self.dll.PdhOpenQueryW(None, 0, c.byref(self.query)):
            return
        for key, path in {
            "dedicated": r"\GPU Process Memory(*)\Dedicated Usage",
            "shared": r"\GPU Process Memory(*)\Shared Usage",
            "busy_engine": r"\GPU Engine(*)\Utilization Percentage",
        }.items():
            counter = c.c_void_p()
            if not self.dll.PdhAddEnglishCounterW(self.query, path, 0, c.byref(counter)):
                self.counters[key] = counter
        self.primed = False

    def read(self, pid):
        if not self.counters or self.dll.PdhCollectQueryData(self.query):
            return {}
        result = {}
        for key, counter in self.counters.items():
            if key == "busy_engine" and not self.primed:
                continue
            size, count = c.c_ulong(), c.c_ulong()
            args = counter, 0x200, c.byref(size), c.byref(count)
            read = self.dll.PdhGetFormattedCounterArrayW
            read(*args, None)
            if not 0 < size.value < 16 * 1024**2:
                continue
            buf = c.create_string_buffer(size.value)
            if read(*args, buf) or count.value * c.sizeof(Item) > len(buf):
                continue
            entries = c.cast(buf, c.POINTER(Item))
            values = [entries[i].data.value for i in range(count.value)
                      if entries[i].data.status in (0, 1) and
                      (entries[i].name or "").startswith(f"pid_{pid}_")]
            if values:
                result[key] = round(max(values), 2) if key == "busy_engine" else int(sum(values))
        self.primed = True
        return result

    def close(self):
        if self.query:
            self.dll.PdhCloseQuery(self.query)
            self.query = None
