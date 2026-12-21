export LC_ALL=C
process_ticks() {
    for proc_file in /proc/[0-9]*/stat; do
        if IFS= read -r proc_line 2>/dev/null < "$proc_file"; then
            printf '%s\n' "$proc_line"
        fi
    done | awk '{
        pid = $1
        sub(/^.*\) /, "")
        if (NF >= 20 && $12 ~ /^[0-9]+$/ && $13 ~ /^[0-9]+$/ && $20 ~ /^[0-9]+$/)
            printf "%s %s %.0f\n", pid, $20, $12 + $13
    }'
}
printf '==CPU1==\n'
head -n 1 /proc/stat
printf '==PROC_HZ==\n'
getconf CLK_TCK
printf '==PROC_TIME1==\n'
cat /proc/uptime
printf '==PROC_TICKS1==\n'
process_ticks
sleep 1
printf '==CPU2==\n'
head -n 1 /proc/stat
printf '==PROC_TIME2==\n'
cat /proc/uptime
printf '==PROC_TICKS2==\n'
process_ticks
printf '==MEM==\n'
cat /proc/meminfo
printf '==UPTIME==\n'
cat /proc/uptime
printf '==LOAD==\n'
cat /proc/loadavg
printf '==ARCH==\n'
uname -m
printf '==NET==\n'
cat /proc/net/dev
printf '==DISK==\n'
timeout 1 df -B1 -P -x tmpfs -x devtmpfs -x squashfs -x overlay
printf '==PROC==\n'
ps -eo pid,ppid,user:32,pcpu,pmem,rss,etimes,comm --sort=-pcpu --no-headers
printf '==CORE_END==\n'
printf '==SYSTEMD==\n'
systemd_units=$(timeout 1 systemctl list-units --type=service --state=running,failed --no-legend --plain --no-pager 2>/dev/null)
printf '%s\n' "$systemd_units"
printf '==SYSTEMD_RESOURCES==\n'
printf '%s\n' "$systemd_units" | awk '$1 ~ /^[[:alnum:]_:.@\\-]+\.service$/ {printf "%s%c", $1, 0}' |
    timeout 1 xargs -0 -r systemctl show --no-pager -p Id -p InvocationID -p CPUUsageNSec -p MemoryCurrent -p TasksCurrent -- 2>/dev/null
printf '==GPU==\n'
if command -v nvidia-smi >/dev/null 2>&1; then
    gpu_rows=$(timeout 5 nvidia-smi --query-gpu=index,uuid,name,utilization.gpu,memory.used,memory.total,temperature.gpu,power.draw,memory.free --format=csv,noheader,nounits 2>&1)
    gpu_rc=$?
    if [ "$gpu_rc" -eq 0 ]; then
        printf '%s\n' "$gpu_rows"
        printf '==GPU_APPS==\n'
        gpu_apps=$(timeout 5 nvidia-smi --query-compute-apps=gpu_uuid,pid,process_name,used_gpu_memory --format=csv,noheader,nounits 2>/dev/null)
        if [ "$?" -eq 0 ]; then
            printf '%s\n' "$gpu_apps"
            if [ -n "$gpu_apps" ]; then
                printf '==GPU_USERS==\n'
                ps -eo pid=,user:32=
            fi
        else
            printf '==GPU_APPS_ERROR==\n'
        fi
    else
        printf '==GPU_ERROR==\n'
        if [ "$gpu_rc" -eq 124 ]; then
            printf 'nvidia-smi 查询超时（5 秒）\n'
        elif [ -n "$gpu_rows" ]; then
            printf '%s\n' "$gpu_rows" | head -n 3
        else
            printf 'nvidia-smi 退出码 %s\n' "$gpu_rc"
        fi
    fi
else
    printf '==GPU_UNAVAILABLE==\n'
fi
printf '==DOCKER==\n'
if command -v docker >/dev/null 2>&1; then
    if docker_rows=$(timeout 2 docker ps -a --no-trunc --format '{{.ID}}\t{{.Names}}\t{{.Image}}\t{{.State}}\t{{.Status}}\t{{json (.Label "com.docker.compose.project")}}\t{{json (.Label "com.docker.compose.service")}}' 2>/dev/null); then
        printf '%s\n==DOCKER_OK==\n' "$docker_rows"
        printf '==DOCKER_TIME==\n'
        date +%s
        printf '==DOCKER_STARTED==\n'
        printf '%s\n' "$docker_rows" | awk -F '\t' 'length($1) == 64 && $1 ~ /^[0-9a-f]+$/ {print $1}' |
            timeout 2 xargs -r docker inspect --type=container --format '{{printf "%s\t%s" .Id .State.StartedAt}}' 2>/dev/null
    fi
    printf '==DOCKER_STATS==\n'
    timeout 2 docker stats --no-stream --no-trunc --format '{{.ID}}\t{{.CPUPerc}}\t{{.MemUsage}}\t{{.MemPerc}}\t{{.NetIO}}\t{{.BlockIO}}\t{{.PIDs}}' 2>/dev/null
fi
printf '==END==\n'
