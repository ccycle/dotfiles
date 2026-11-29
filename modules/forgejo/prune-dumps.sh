set -eu
dir=$1
keep=$2
ls -1t "$dir"/forgejo-dump-*.zip | tail -n +$((keep + 1)) | xargs -r rm -f
ls -1 "$dir"/forgejo-dump-*.zip | wc -l
