#!/usr/bin/env bash
# Runs a filled in recipe the way the build server of F-Droid does, inside its
# own container image. The steps follow the job "fdroid build" in .gitlab-ci.yml
# of https://gitlab.com/fdroid/fdroiddata. The workflow fdroid.yml calls it:
#
#   docker run --rm -v "$PWD/fdroid:/work" registry.gitlab.com/fdroid/fdroidserver:buildserver-trixie \
#     bash /work/build-like-fdroid.sh
#
# /work holds the recipe dev.senseiissei.caruspex.yml and gets the APK.
set -euo pipefail

app=dev.senseiissei.caruspex
# shellcheck disable=SC1091
source /etc/profile.d/bsenv.sh
code=$(sed -n 's/^CurrentVersionCode: //p' "/work/$app.yml")

apt-get update
apt-get install -y sudo openjdk-21-jdk-headless
update-alternatives --set java /usr/lib/jvm/java-21-openjdk-amd64/bin/java
sdkmanager "platform-tools" "build-tools;31.0.0"

rm -rf "$fdroidserver"
git clone --depth 1 https://gitlab.com/fdroid/fdroidserver.git "$fdroidserver"

cd "$home_vagrant"
mkdir -p metadata build logs tmp unsigned srclibs .android .gradle
cp "/work/$app.yml" metadata/
echo 'sdk_path: /opt/android-sdk' > config.yml
chmod 0600 config.yml
# The categories are a list in fdroiddata, lint knows none without it.
mkdir -p config
curl -fsSL --retry 3 -o config/categories.yml \
  https://gitlab.com/fdroid/fdroiddata/-/raw/master/config/categories.yml
chown -R vagrant "$home_vagrant"

run() {
  sudo --preserve-env --user vagrant env \
    "PATH=$fdroidserver:$(sudo --user vagrant -i printenv PATH)" \
    "PYTHONPATH=$fdroidserver:$fdroidserver/examples" PYTHONUNBUFFERED=true \
    "HOME=$home_vagrant" "GRADLE_USER_HOME=$home_vagrant/.gradle" fdroid "$@"
}

run lint "$app"
# The form fdroiddata wants; its own CI refuses any other.
cp "metadata/$app.yml" /tmp/before.yml
run rewritemeta "$app"
diff -u /tmp/before.yml "metadata/$app.yml" || echo "::warning::fdroid rewritemeta wants another form, see above."
cp "metadata/$app.yml" "/work/$app.rewritten.yml"

run fetchsrclibs "$app:$code" --verbose
(unset CI && run build --verbose --test --refresh-scanner --on-server --no-tarball "$app:$code")
cp "tmp/${app}_$code.apk" /work/
