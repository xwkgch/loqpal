#!/usr/bin/env bash
set -euo pipefail
umask 077
cd -- "$(dirname -- "$0")"
config=${XDG_CONFIG_HOME:-"$HOME/.config"}
data=${XDG_DATA_HOME:-"$HOME/.local/share"}
root=$data/loqpal/install
units=$config/systemd/user
bin=$HOME/.local/bin/loqpal
plasma=0 qs=0 dms=0 mt=0 assets=0 reload=1 uninstall=0 rollback=0
binary=
while (($#)); do
    case "$1" in
        --with-plasma) plasma=1 ;;
        --with-quickshell) qs=1 ;;
        --with-dms) dms=1 ;;
        --with-translation) mt=1 ;;
        --with-assets) assets=1 ;;
        --no-reload) reload=0 ;;
        --binary) shift; binary=$1 ;;
        --uninstall) uninstall=1 ;;
        --rollback) rollback=1 ;;
        --help) echo 'install.sh [--binary FILE] [--with-plasma] [--with-quickshell] [--with-dms] [--with-translation] [--with-assets] [--no-reload] [--rollback | --uninstall]'; exit 0 ;;
        *) echo "未知参数 $1" >&2; exit 2 ;;
    esac
    shift
done
[[ "$HOME" = /* && "$data" = /* && "$config" = /* ]]
mkdir -p "$root"
exec 9>"$root/lock"
flock -n 9 || exit 3
declare -A targets=(
    [cli]="$bin"
    [backend]="$units/loqpal-backend.service"
    [server]="$units/loqpal-server.service"
    [proxy]="$units/loqpal-mt.service"
    [wants]="$units/loqpal-server.service.d/translation.conf"
    [plasma]="$data/plasma/plasmoids/io.github.gch.loqpal"
    [qs]="$config/quickshell/loqpal"
    [dms]="$config/dms/plugins/loqpal"
)
fingerprint() {
    if [[ -d "$1" ]]; then
        (cd "$1"; find . -type f -print0 | sort -z | xargs -0 -r sha256sum | sha256sum | cut -d' ' -f1)
    else sha256sum <"$1" | cut -d' ' -f1; fi
}
# Only paths from the built-in table may ever be replaced or removed.
for key in "${!targets[@]}"; do
    dest=${targets[$key]}
    if [[ -L "$dest" ]]; then echo "拒绝覆盖符号链接 $dest" >&2; exit 1; fi
    if [[ -f "$root/$key.sha" && -e "$dest" ]]; then
        [[ $(fingerprint "$dest") == "$(cat "$root/$key.sha")" ]] || { echo "已修改，保留 $dest" >&2; exit 1; }
    fi
done
reload_units() {
    if ((reload)); then systemctl --user daemon-reload; fi
}
if ((uninstall)); then
    if ((reload)); then
        for service in loqpal-server.service loqpal-backend.service loqpal-mt.service; do
            if systemctl --user is-active --quiet "$service" || systemctl --user is-enabled --quiet "$service"; then
                echo "请先停用 $service" >&2; exit 1
            fi
        done
    fi
    for key in "${!targets[@]}"; do
        if [[ -f "$root/$key.sha" ]]; then rm -rf -- "${targets[$key]}"; rm -- "$root/$key.sha"; fi
    done
    reload_units
    echo "已卸载程序，保留配置、模型和用户数据。"
    exit
fi
stage=$(mktemp -d "$root/stage.XXXXXXXX")
trap 'rm -rf -- "$stage"' EXIT
if ((rollback)); then
    [[ -f "$root/previous/cli" ]] || { echo "没有可用的安装备份" >&2; exit 1; }
    cp -a "$root/previous/." "$stage/"
else
    if [[ -z "$binary" && ! -f Cargo.toml && -x ./bin/loqpal ]]; then
        binary=./bin/loqpal
    fi
    if [[ -z "$binary" ]]; then
        cargo build --locked --release --package loqpal
        binary=${CARGO_TARGET_DIR:-target}/release/loqpal
    fi
    [[ "$("$binary" --version)" == 'loqpal '* ]] || { echo "无效的 loqpal 二进制文件" >&2; exit 1; }
    install -m755 "$binary" "$stage/cli"
    install -m600 systemd/loqpal-backend.service "$stage/backend"
    install -m600 systemd/loqpal-server.service "$stage/server"
    install -m600 systemd/loqpal-mt.service "$stage/proxy"
    if ((mt)) || [[ -f "$root/wants.sha" ]]; then cp systemd/translation.conf "$stage/wants"; fi
    if ((plasma)) || [[ -f "$root/plasma.sha" ]]; then cp -RL frontends/plasma "$stage/plasma"; fi
    if ((qs)) || [[ -f "$root/qs.sha" ]]; then cp -RL frontends/quickshell "$stage/qs"; fi
    if ((dms)) || [[ -f "$root/dms.sha" ]]; then cp -RL frontends/dms "$stage/dms"; fi
fi
for key in "${!targets[@]}"; do
    dest=${targets[$key]}
    if [[ -e "$stage/$key" && -e "$dest" && ! -f "$root/$key.sha" ]]; then
        echo "已有非本安装器管理的文件 $dest" >&2; exit 1
    fi
    if [[ -f "$root/$key.sha" && -e "$dest" ]]; then
        mkdir -p "$stage/old"
        cp -a "$dest" "$stage/old/$key"
    fi
done
if [[ -d "$stage/old" ]]; then
    rm -rf -- "$root/previous"
    mv "$stage/old" "$root/previous"
fi
for key in "${!targets[@]}"; do
    dest=${targets[$key]}
    if [[ -e "$stage/$key" ]]; then
        mkdir -p "$(dirname "$dest")"
        tmp=$(mktemp -d "$(dirname "$dest")/.loqpal-install.XXXXXXXX")
        cp -a "$stage/$key" "$tmp/new"
        if [[ -d "$dest" ]]; then mv "$dest" "$tmp/old"; fi
        if ! mv -T "$tmp/new" "$dest"; then
            if [[ -d "$tmp/old" ]]; then mv "$tmp/old" "$dest"; fi
            exit 1
        fi
        rm -rf -- "$tmp"
        fingerprint "$dest" >"$root/$key.sha"
    elif ((rollback)) && [[ -f "$root/$key.sha" ]]; then
        rm -rf -- "$dest"; rm "$root/$key.sha"
    fi
done
reload_units
echo "安装完成。没有启停推理服务，也没有覆盖用户配置。"
if [[ -f "$config/loqpal/settings.toml" ]]; then
    if ((assets)); then "$bin" acts build --phase p1; fi
    echo '已保留现有配置。请执行 ~/.local/bin/loqpal doctor 检查服务单元和端口。'
else
    init="loqpal init"
    if [[ -f "$root/wants.sha" ]]; then init+=" --with-translation"; fi
    echo "运行 $init 创建配置，再用 loqpal set api-key 设置密钥。"
    if ((assets)); then echo '设置 assets.source 后运行 loqpal acts build --phase p1。'; fi
fi
