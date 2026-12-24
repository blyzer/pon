//! Native configuration selectors shared by os and posix.

#[cfg(target_os = "linux")]
pub(crate) const PATHCONF_NAMES: &[(&str, i32)] = &[
	("PC_ALLOC_SIZE_MIN", libc::_PC_ALLOC_SIZE_MIN),
	("PC_ASYNC_IO", libc::_PC_ASYNC_IO),
	("PC_CHOWN_RESTRICTED", libc::_PC_CHOWN_RESTRICTED),
	("PC_FILESIZEBITS", libc::_PC_FILESIZEBITS),
	("PC_LINK_MAX", libc::_PC_LINK_MAX),
	("PC_MAX_CANON", libc::_PC_MAX_CANON),
	("PC_MAX_INPUT", libc::_PC_MAX_INPUT),
	("PC_NAME_MAX", libc::_PC_NAME_MAX),
	("PC_NO_TRUNC", libc::_PC_NO_TRUNC),
	("PC_PATH_MAX", libc::_PC_PATH_MAX),
	("PC_PIPE_BUF", libc::_PC_PIPE_BUF),
	("PC_PRIO_IO", libc::_PC_PRIO_IO),
	("PC_REC_INCR_XFER_SIZE", libc::_PC_REC_INCR_XFER_SIZE),
	("PC_REC_MAX_XFER_SIZE", libc::_PC_REC_MAX_XFER_SIZE),
	("PC_REC_MIN_XFER_SIZE", libc::_PC_REC_MIN_XFER_SIZE),
	("PC_REC_XFER_ALIGN", libc::_PC_REC_XFER_ALIGN),
	("PC_SOCK_MAXBUF", libc::_PC_SOCK_MAXBUF),
	("PC_SYMLINK_MAX", libc::_PC_SYMLINK_MAX),
	("PC_SYNC_IO", libc::_PC_SYNC_IO),
	("PC_VDISABLE", libc::_PC_VDISABLE),
];

#[cfg(not(target_os = "linux"))]
pub(crate) const PATHCONF_NAMES: &[(&str, i32)] = &[
	#[cfg(not(target_os = "netbsd"))]
	("PC_ALLOC_SIZE_MIN", libc::_PC_ALLOC_SIZE_MIN),
	#[cfg(not(target_os = "netbsd"))]
	("PC_ASYNC_IO", libc::_PC_ASYNC_IO),
	("PC_CHOWN_RESTRICTED", libc::_PC_CHOWN_RESTRICTED),
	#[cfg(not(target_os = "android"))]
	("PC_FILESIZEBITS", libc::_PC_FILESIZEBITS),
	("PC_LINK_MAX", libc::_PC_LINK_MAX),
	("PC_MAX_CANON", libc::_PC_MAX_CANON),
	("PC_MAX_INPUT", libc::_PC_MAX_INPUT),
	#[cfg(not(any(target_os = "openbsd", target_os = "android")))]
	("PC_MIN_HOLE_SIZE", libc::_PC_MIN_HOLE_SIZE),
	("PC_NAME_MAX", libc::_PC_NAME_MAX),
	("PC_NO_TRUNC", libc::_PC_NO_TRUNC),
	("PC_PATH_MAX", libc::_PC_PATH_MAX),
	("PC_PIPE_BUF", libc::_PC_PIPE_BUF),
	#[cfg(not(target_os = "netbsd"))]
	("PC_PRIO_IO", libc::_PC_PRIO_IO),
	#[cfg(not(target_os = "netbsd"))]
	("PC_REC_INCR_XFER_SIZE", libc::_PC_REC_INCR_XFER_SIZE),
	#[cfg(not(target_os = "netbsd"))]
	("PC_REC_MAX_XFER_SIZE", libc::_PC_REC_MAX_XFER_SIZE),
	#[cfg(not(target_os = "netbsd"))]
	("PC_REC_MIN_XFER_SIZE", libc::_PC_REC_MIN_XFER_SIZE),
	#[cfg(not(target_os = "netbsd"))]
	("PC_REC_XFER_ALIGN", libc::_PC_REC_XFER_ALIGN),
	("PC_SYMLINK_MAX", libc::_PC_SYMLINK_MAX),
	("PC_SYNC_IO", libc::_PC_SYNC_IO),
	("PC_VDISABLE", libc::_PC_VDISABLE),
];

// sysconf selectors are platform-specific. Keep lookup and the public
// sysconf_names dictionary backed by the same native constants.
pub(crate) const SYSCONF_NAMES: &[(&str, i32)] = &[
	("SC_2_CHAR_TERM", libc::_SC_2_CHAR_TERM),
	("SC_2_C_BIND", libc::_SC_2_C_BIND),
	("SC_2_C_DEV", libc::_SC_2_C_DEV),
	("SC_2_FORT_DEV", libc::_SC_2_FORT_DEV),
	("SC_2_FORT_RUN", libc::_SC_2_FORT_RUN),
	("SC_2_LOCALEDEF", libc::_SC_2_LOCALEDEF),
	("SC_2_SW_DEV", libc::_SC_2_SW_DEV),
	("SC_2_UPE", libc::_SC_2_UPE),
	("SC_2_VERSION", libc::_SC_2_VERSION),
	("SC_AIO_LISTIO_MAX", libc::_SC_AIO_LISTIO_MAX),
	("SC_AIO_MAX", libc::_SC_AIO_MAX),
	#[cfg(not(target_os = "netbsd"))]
	("SC_AIO_PRIO_DELTA_MAX", libc::_SC_AIO_PRIO_DELTA_MAX),
	("SC_ARG_MAX", libc::_SC_ARG_MAX),
	("SC_ASYNCHRONOUS_IO", libc::_SC_ASYNCHRONOUS_IO),
	("SC_ATEXIT_MAX", libc::_SC_ATEXIT_MAX),
	#[cfg(target_os = "linux")]
	("SC_AVPHYS_PAGES", libc::_SC_AVPHYS_PAGES),
	("SC_BC_BASE_MAX", libc::_SC_BC_BASE_MAX),
	("SC_BC_DIM_MAX", libc::_SC_BC_DIM_MAX),
	("SC_BC_SCALE_MAX", libc::_SC_BC_SCALE_MAX),
	("SC_BC_STRING_MAX", libc::_SC_BC_STRING_MAX),
	("SC_CHILD_MAX", libc::_SC_CHILD_MAX),
	("SC_CLK_TCK", libc::_SC_CLK_TCK),
	("SC_COLL_WEIGHTS_MAX", libc::_SC_COLL_WEIGHTS_MAX),
	("SC_DELAYTIMER_MAX", libc::_SC_DELAYTIMER_MAX),
	("SC_EXPR_NEST_MAX", libc::_SC_EXPR_NEST_MAX),
	("SC_FSYNC", libc::_SC_FSYNC),
	("SC_GETGR_R_SIZE_MAX", libc::_SC_GETGR_R_SIZE_MAX),
	("SC_GETPW_R_SIZE_MAX", libc::_SC_GETPW_R_SIZE_MAX),
	("SC_IOV_MAX", libc::_SC_IOV_MAX),
	("SC_JOB_CONTROL", libc::_SC_JOB_CONTROL),
	("SC_LINE_MAX", libc::_SC_LINE_MAX),
	("SC_LOGIN_NAME_MAX", libc::_SC_LOGIN_NAME_MAX),
	("SC_MAPPED_FILES", libc::_SC_MAPPED_FILES),
	("SC_MEMLOCK", libc::_SC_MEMLOCK),
	("SC_MEMLOCK_RANGE", libc::_SC_MEMLOCK_RANGE),
	("SC_MEMORY_PROTECTION", libc::_SC_MEMORY_PROTECTION),
	("SC_MESSAGE_PASSING", libc::_SC_MESSAGE_PASSING),
	("SC_MQ_OPEN_MAX", libc::_SC_MQ_OPEN_MAX),
	("SC_MQ_PRIO_MAX", libc::_SC_MQ_PRIO_MAX),
	("SC_NGROUPS_MAX", libc::_SC_NGROUPS_MAX),
	("SC_NPROCESSORS_CONF", libc::_SC_NPROCESSORS_CONF),
	("SC_NPROCESSORS_ONLN", libc::_SC_NPROCESSORS_ONLN),
	#[cfg(target_os = "linux")]
	("SC_NZERO", libc::_SC_NZERO),
	("SC_OPEN_MAX", libc::_SC_OPEN_MAX),
	("SC_PAGESIZE", libc::_SC_PAGESIZE),
	("SC_PAGE_SIZE", libc::_SC_PAGE_SIZE),
	#[cfg(any(
		target_os = "linux",
		target_vendor = "apple",
		target_os = "android",
		target_os = "solaris",
		target_os = "illumos"
	))]
	("SC_PASS_MAX", libc::_SC_PASS_MAX),
	("SC_PHYS_PAGES", libc::_SC_PHYS_PAGES),
	#[cfg(not(target_os = "netbsd"))]
	("SC_PRIORITIZED_IO", libc::_SC_PRIORITIZED_IO),
	("SC_PRIORITY_SCHEDULING", libc::_SC_PRIORITY_SCHEDULING),
	#[cfg(not(target_os = "netbsd"))]
	("SC_REALTIME_SIGNALS", libc::_SC_REALTIME_SIGNALS),
	("SC_RE_DUP_MAX", libc::_SC_RE_DUP_MAX),
	#[cfg(not(target_os = "netbsd"))]
	("SC_RTSIG_MAX", libc::_SC_RTSIG_MAX),
	("SC_SAVED_IDS", libc::_SC_SAVED_IDS),
	("SC_SEMAPHORES", libc::_SC_SEMAPHORES),
	("SC_SEM_NSEMS_MAX", libc::_SC_SEM_NSEMS_MAX),
	#[cfg(not(target_os = "netbsd"))]
	("SC_SEM_VALUE_MAX", libc::_SC_SEM_VALUE_MAX),
	("SC_SHARED_MEMORY_OBJECTS", libc::_SC_SHARED_MEMORY_OBJECTS),
	#[cfg(not(target_os = "netbsd"))]
	("SC_SIGQUEUE_MAX", libc::_SC_SIGQUEUE_MAX),
	("SC_STREAM_MAX", libc::_SC_STREAM_MAX),
	("SC_SYNCHRONIZED_IO", libc::_SC_SYNCHRONIZED_IO),
	("SC_THREADS", libc::_SC_THREADS),
	("SC_THREAD_ATTR_STACKADDR", libc::_SC_THREAD_ATTR_STACKADDR),
	("SC_THREAD_ATTR_STACKSIZE", libc::_SC_THREAD_ATTR_STACKSIZE),
	("SC_THREAD_DESTRUCTOR_ITERATIONS", libc::_SC_THREAD_DESTRUCTOR_ITERATIONS),
	("SC_THREAD_KEYS_MAX", libc::_SC_THREAD_KEYS_MAX),
	("SC_THREAD_PRIORITY_SCHEDULING", libc::_SC_THREAD_PRIORITY_SCHEDULING),
	("SC_THREAD_PRIO_INHERIT", libc::_SC_THREAD_PRIO_INHERIT),
	("SC_THREAD_PRIO_PROTECT", libc::_SC_THREAD_PRIO_PROTECT),
	("SC_THREAD_PROCESS_SHARED", libc::_SC_THREAD_PROCESS_SHARED),
	("SC_THREAD_SAFE_FUNCTIONS", libc::_SC_THREAD_SAFE_FUNCTIONS),
	("SC_THREAD_STACK_MIN", libc::_SC_THREAD_STACK_MIN),
	("SC_THREAD_THREADS_MAX", libc::_SC_THREAD_THREADS_MAX),
	("SC_TIMERS", libc::_SC_TIMERS),
	("SC_TIMER_MAX", libc::_SC_TIMER_MAX),
	("SC_TTY_NAME_MAX", libc::_SC_TTY_NAME_MAX),
	("SC_TZNAME_MAX", libc::_SC_TZNAME_MAX),
	#[cfg(target_os = "linux")]
	("SC_UIO_MAXIOV", libc::_SC_UIO_MAXIOV),
	("SC_VERSION", libc::_SC_VERSION),
	#[cfg(any(
		target_os = "linux",
		target_vendor = "apple",
		target_os = "android",
		target_os = "solaris",
		target_os = "illumos"
	))]
	("SC_XBS5_ILP32_OFF32", libc::_SC_XBS5_ILP32_OFF32),
	#[cfg(any(
		target_os = "linux",
		target_vendor = "apple",
		target_os = "android",
		target_os = "solaris",
		target_os = "illumos"
	))]
	("SC_XBS5_ILP32_OFFBIG", libc::_SC_XBS5_ILP32_OFFBIG),
	#[cfg(any(
		target_os = "linux",
		target_vendor = "apple",
		target_os = "android",
		target_os = "solaris",
		target_os = "illumos"
	))]
	("SC_XBS5_LP64_OFF64", libc::_SC_XBS5_LP64_OFF64),
	#[cfg(any(
		target_os = "linux",
		target_vendor = "apple",
		target_os = "android",
		target_os = "solaris",
		target_os = "illumos"
	))]
	("SC_XBS5_LPBIG_OFFBIG", libc::_SC_XBS5_LPBIG_OFFBIG),
	#[cfg(not(target_os = "netbsd"))]
	("SC_XOPEN_CRYPT", libc::_SC_XOPEN_CRYPT),
	#[cfg(not(target_os = "netbsd"))]
	("SC_XOPEN_ENH_I18N", libc::_SC_XOPEN_ENH_I18N),
	#[cfg(not(target_os = "netbsd"))]
	("SC_XOPEN_LEGACY", libc::_SC_XOPEN_LEGACY),
	#[cfg(not(target_os = "netbsd"))]
	("SC_XOPEN_REALTIME", libc::_SC_XOPEN_REALTIME),
	#[cfg(not(target_os = "netbsd"))]
	("SC_XOPEN_REALTIME_THREADS", libc::_SC_XOPEN_REALTIME_THREADS),
	#[cfg(not(target_os = "netbsd"))]
	("SC_XOPEN_SHM", libc::_SC_XOPEN_SHM),
	#[cfg(not(target_os = "netbsd"))]
	("SC_XOPEN_UNIX", libc::_SC_XOPEN_UNIX),
	#[cfg(not(target_os = "netbsd"))]
	("SC_XOPEN_VERSION", libc::_SC_XOPEN_VERSION),
	#[cfg(not(any(target_os = "netbsd", target_os = "openbsd")))]
	("SC_XOPEN_XCU_VERSION", libc::_SC_XOPEN_XCU_VERSION),
	#[cfg(target_os = "linux")]
	("SC_XOPEN_XPG2", libc::_SC_XOPEN_XPG2),
	#[cfg(target_os = "linux")]
	("SC_XOPEN_XPG3", libc::_SC_XOPEN_XPG3),
	#[cfg(target_os = "linux")]
	("SC_XOPEN_XPG4", libc::_SC_XOPEN_XPG4),
	#[cfg(all(target_os = "linux", target_env = "gnu"))]
	("SC_2_C_VERSION", libc::_SC_2_C_VERSION),
	#[cfg(all(target_os = "linux", target_env = "gnu"))]
	("SC_CHARCLASS_NAME_MAX", libc::_SC_CHARCLASS_NAME_MAX),
	#[cfg(all(target_os = "linux", target_env = "gnu"))]
	("SC_CHAR_BIT", libc::_SC_CHAR_BIT),
	#[cfg(all(target_os = "linux", target_env = "gnu"))]
	("SC_CHAR_MAX", libc::_SC_CHAR_MAX),
	#[cfg(all(target_os = "linux", target_env = "gnu"))]
	("SC_CHAR_MIN", libc::_SC_CHAR_MIN),
	#[cfg(all(target_os = "linux", target_env = "gnu"))]
	("SC_EQUIV_CLASS_MAX", libc::_SC_EQUIV_CLASS_MAX),
	#[cfg(all(target_os = "linux", target_env = "gnu"))]
	("SC_INT_MAX", libc::_SC_INT_MAX),
	#[cfg(all(target_os = "linux", target_env = "gnu"))]
	("SC_INT_MIN", libc::_SC_INT_MIN),
	#[cfg(all(target_os = "linux", target_env = "gnu"))]
	("SC_LONG_BIT", libc::_SC_LONG_BIT),
	#[cfg(all(target_os = "linux", target_env = "gnu"))]
	("SC_MB_LEN_MAX", libc::_SC_MB_LEN_MAX),
	#[cfg(all(target_os = "linux", target_env = "gnu"))]
	("SC_NL_ARGMAX", libc::_SC_NL_ARGMAX),
	#[cfg(all(target_os = "linux", target_env = "gnu"))]
	("SC_NL_LANGMAX", libc::_SC_NL_LANGMAX),
	#[cfg(all(target_os = "linux", target_env = "gnu"))]
	("SC_NL_MSGMAX", libc::_SC_NL_MSGMAX),
	#[cfg(all(target_os = "linux", target_env = "gnu"))]
	("SC_NL_NMAX", libc::_SC_NL_NMAX),
	#[cfg(all(target_os = "linux", target_env = "gnu"))]
	("SC_NL_SETMAX", libc::_SC_NL_SETMAX),
	#[cfg(all(target_os = "linux", target_env = "gnu"))]
	("SC_NL_TEXTMAX", libc::_SC_NL_TEXTMAX),
	#[cfg(all(target_os = "linux", target_env = "gnu"))]
	("SC_PII", libc::_SC_PII),
	#[cfg(all(target_os = "linux", target_env = "gnu"))]
	("SC_PII_INTERNET", libc::_SC_PII_INTERNET),
	#[cfg(all(target_os = "linux", target_env = "gnu"))]
	("SC_PII_INTERNET_DGRAM", libc::_SC_PII_INTERNET_DGRAM),
	#[cfg(all(target_os = "linux", target_env = "gnu"))]
	("SC_PII_INTERNET_STREAM", libc::_SC_PII_INTERNET_STREAM),
	#[cfg(all(target_os = "linux", target_env = "gnu"))]
	("SC_PII_OSI", libc::_SC_PII_OSI),
	#[cfg(all(target_os = "linux", target_env = "gnu"))]
	("SC_PII_OSI_CLTS", libc::_SC_PII_OSI_CLTS),
	#[cfg(all(target_os = "linux", target_env = "gnu"))]
	("SC_PII_OSI_COTS", libc::_SC_PII_OSI_COTS),
	#[cfg(all(target_os = "linux", target_env = "gnu"))]
	("SC_PII_OSI_M", libc::_SC_PII_OSI_M),
	#[cfg(all(target_os = "linux", target_env = "gnu"))]
	("SC_PII_SOCKET", libc::_SC_PII_SOCKET),
	#[cfg(all(target_os = "linux", target_env = "gnu"))]
	("SC_PII_XTI", libc::_SC_PII_XTI),
	#[cfg(all(target_os = "linux", target_env = "gnu"))]
	("SC_POLL", libc::_SC_POLL),
	#[cfg(all(target_os = "linux", target_env = "gnu"))]
	("SC_SCHAR_MAX", libc::_SC_SCHAR_MAX),
	#[cfg(all(target_os = "linux", target_env = "gnu"))]
	("SC_SCHAR_MIN", libc::_SC_SCHAR_MIN),
	#[cfg(all(target_os = "linux", target_env = "gnu"))]
	("SC_SELECT", libc::_SC_SELECT),
	#[cfg(all(target_os = "linux", target_env = "gnu"))]
	("SC_SHRT_MAX", libc::_SC_SHRT_MAX),
	#[cfg(all(target_os = "linux", target_env = "gnu"))]
	("SC_SHRT_MIN", libc::_SC_SHRT_MIN),
	#[cfg(all(target_os = "linux", target_env = "gnu"))]
	("SC_SSIZE_MAX", libc::_SC_SSIZE_MAX),
	#[cfg(all(target_os = "linux", target_env = "gnu"))]
	("SC_T_IOV_MAX", libc::_SC_T_IOV_MAX),
	#[cfg(all(target_os = "linux", target_env = "gnu"))]
	("SC_UCHAR_MAX", libc::_SC_UCHAR_MAX),
	#[cfg(all(target_os = "linux", target_env = "gnu"))]
	("SC_UINT_MAX", libc::_SC_UINT_MAX),
	#[cfg(all(target_os = "linux", target_env = "gnu"))]
	("SC_ULONG_MAX", libc::_SC_ULONG_MAX),
	#[cfg(all(target_os = "linux", target_env = "gnu"))]
	("SC_USHRT_MAX", libc::_SC_USHRT_MAX),
	#[cfg(all(target_os = "linux", target_env = "gnu"))]
	("SC_WORD_BIT", libc::_SC_WORD_BIT),
];
